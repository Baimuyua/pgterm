use crate::client::{InnerClient, Responses};
use crate::codec::FrontendMessage;
use crate::connection::RequestMessages;
use crate::query::extract_row_affected;
use crate::{Error, SimpleQueryMessage, SimpleQueryRow};
use bytes::Bytes;
use fallible_iterator::FallibleIterator;
use futures_util::Stream;
use log::debug;
use pin_project_lite::pin_project;
use postgres_protocol::message::backend::Message;
use postgres_protocol::message::frontend;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

/// Information about a column of a single query row.
#[derive(Debug)]
pub struct SimpleColumn {
    name: String,
    type_oid: u32,
}

impl SimpleColumn {
    pub(crate) fn new(name: String, type_oid: u32) -> SimpleColumn {
        SimpleColumn { name, type_oid }
    }

    /// Returns the name of the column.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The PostgreSQL object identifier for the column type.
    pub fn type_oid(&self) -> u32 {
        self.type_oid
    }
}

pub async fn simple_query(client: &InnerClient, query: &str) -> Result<SimpleQueryStream, Error> {
    debug!("executing simple query: {query}");

    let buf = encode(client, query)?;
    let responses = client.send(RequestMessages::Single(FrontendMessage::Raw(buf)))?;

    Ok(SimpleQueryStream {
        responses,
        columns: None,
        finished: false,
        #[cfg(feature = "pgcli-protocol-metadata")]
        limit: crate::row_limit::current().and_then(|policy| policy.limit),
        #[cfg(not(feature = "pgcli-protocol-metadata"))]
        limit: None,
        retained: 0,
    })
}

pub async fn batch_execute(client: &InnerClient, query: &str) -> Result<(), Error> {
    debug!("executing statement batch: {query}");

    let buf = encode(client, query)?;
    let mut responses = client.send(RequestMessages::Single(FrontendMessage::Raw(buf)))?;

    loop {
        match responses.next().await? {
            Message::ReadyForQuery(_) => return Ok(()),
            Message::CommandComplete(_)
            | Message::EmptyQueryResponse
            | Message::RowDescription(_)
            | Message::DataRow(_) => {}
            _ => return Err(Error::unexpected_message()),
        }
    }
}

fn encode(client: &InnerClient, query: &str) -> Result<Bytes, Error> {
    client.with_buf(|buf| {
        frontend::query(query, buf).map_err(Error::encode)?;
        Ok(buf.split().freeze())
    })
}

pin_project! {
    /// A stream of simple query results.
    #[project(!Unpin)]
    pub struct SimpleQueryStream {
        responses: Responses,
        columns: Option<Arc<[SimpleColumn]>>,
        finished: bool,
        limit: Option<usize>,
        retained: usize,
    }
}

impl Stream for SimpleQueryStream {
    type Item = Result<SimpleQueryMessage, Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.project();
        if *this.finished {
            return Poll::Ready(None);
        }
        let message = loop {
            let message = ready!(this.responses.poll_next(cx)?);
            if let Some(limit) = *this.limit {
                match &message {
                    Message::DataRow(_) if *this.retained >= limit => continue,
                    Message::DataRow(_) => *this.retained += 1,
                    Message::RowDescription(_) => *this.retained = 0,
                    _ => {}
                }
            }
            break message;
        };
        match message {
            Message::CommandComplete(body) => {
                let rows = extract_row_affected(&body)?;
                #[cfg(feature = "pgcli-protocol-metadata")]
                {
                    let tag = body.tag().map_err(Error::parse)?.to_owned();
                    Poll::Ready(Some(Ok(SimpleQueryMessage::CommandTag(tag, rows))))
                }
                #[cfg(not(feature = "pgcli-protocol-metadata"))]
                Poll::Ready(Some(Ok(SimpleQueryMessage::CommandComplete(rows))))
            }
            Message::EmptyQueryResponse => {
                Poll::Ready(Some(Ok(SimpleQueryMessage::CommandComplete(0))))
            }
            Message::RowDescription(body) => {
                let columns: Arc<[SimpleColumn]> = body
                    .fields()
                    .map(|f| Ok(SimpleColumn::new(f.name().to_string(), f.type_oid())))
                    .collect::<Vec<_>>()
                    .map_err(Error::parse)?
                    .into();

                *this.columns = Some(columns.clone());
                Poll::Ready(Some(Ok(SimpleQueryMessage::RowDescription(columns))))
            }
            Message::DataRow(body) => {
                let row = match &this.columns {
                    Some(columns) => SimpleQueryRow::new(columns.clone(), body)?,
                    None => return Poll::Ready(Some(Err(Error::unexpected_message()))),
                };
                Poll::Ready(Some(Ok(SimpleQueryMessage::Row(row))))
            }
            Message::ReadyForQuery(body) => {
                *this.finished = true;
                #[cfg(feature = "pgcli-protocol-metadata")]
                {
                    Poll::Ready(Some(Ok(SimpleQueryMessage::TransactionStatus(
                        body.status(),
                    ))))
                }
                #[cfg(not(feature = "pgcli-protocol-metadata"))]
                {
                    let _ = body;
                    Poll::Ready(None)
                }
            }
            _ => Poll::Ready(Some(Err(Error::unexpected_message()))),
        }
    }
}
