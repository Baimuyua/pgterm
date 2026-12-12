//! Scoped for the synchronous postgres client, which polls the query on its
//! calling thread. Capture the policy once, before polling the response.
use crate::{Error, SimpleQueryMessage, SimpleQueryRow, SimpleQueryStream};
use futures_util::TryStreamExt;
use std::cell::Cell;

type Decoder = fn(&SimpleQueryRow) -> Result<Vec<Option<String>>, Error>;

#[derive(Clone, Copy)]
pub(crate) struct Policy {
    pub(crate) limit: Option<usize>,
    decode: Decoder,
}

thread_local! {
    static POLICY: Cell<Option<Policy>> = const {Cell::new(None)};
}

pub(crate) fn current() -> Option<Policy> {
    POLICY.get()
}

/// Decode retained rows directly into the application's output representation.
/// Even after reaching the optional per-result cap, read through every command
/// tag, late error and ReadyForQuery. Only affects synchronous calls in `query`.
pub fn with_simple_query_rows<T>(
    limit: Option<usize>,
    decode: Decoder,
    query: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<Policy>);
    impl Drop for Restore {
        fn drop(&mut self) {
            POLICY.set(self.0);
        }
    }
    let _restore = Restore(POLICY.replace(Some(Policy { limit, decode })));
    query()
}

impl Policy {
    pub(crate) async fn collect(
        self,
        stream: SimpleQueryStream,
    ) -> Result<Vec<SimpleQueryMessage>, Error> {
        use SimpleQueryMessage::{Row, TextRows};
        let mut messages = Vec::new();
        let mut stream = std::pin::pin!(stream);
        while let Some(message) = stream.try_next().await? {
            match message {
                Row(row) => {
                    let cells = (self.decode)(&row)?;
                    match messages.last_mut() {
                        Some(TextRows(rows)) => rows.push(cells),
                        _ => messages.push(TextRows(vec![cells])),
                    }
                }
                other => messages.push(other),
            }
        }
        Ok(messages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_nested_scope_after_unwind() {
        let decoder: Decoder = |_| unreachable!();
        assert!(current().is_none());
        with_simple_query_rows(Some(5), decoder, || {
            let _ = std::panic::catch_unwind(|| {
                with_simple_query_rows(None, decoder, || {
                    assert_eq!(current().unwrap().limit, None);
                    panic!("test guard")
                })
            });
            assert_eq!(current().unwrap().limit, Some(5));
        });
        assert!(current().is_none());
    }
}
