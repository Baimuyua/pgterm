use super::Step;
use crate::Error;
use libgssapi::context::{ClientCtx, CtxFlags, SecurityContext};
use libgssapi::name::Name;
use libgssapi::oid::{GSS_MECH_KRB5, GSS_NT_HOSTBASED_SERVICE};

pub(super) fn initiator(name: String) -> impl FnMut(Option<&[u8]>) -> Result<Step, Error> {
    let mut context = None;
    move |challenge| {
        let ctx = match &mut context {
            Some(ctx) => ctx,
            None => {
                let target = Name::new(name.as_bytes(), Some(GSS_NT_HOSTBASED_SERVICE))
                    .map_err(gss_error)?;
                // The system selects its default initiator credentials. Never
                // delegate the client's credentials to the database server.
                context.insert(ClientCtx::new(
                    None,
                    target,
                    CtxFlags::GSS_C_MUTUAL_FLAG,
                    Some(GSS_MECH_KRB5),
                ))
            }
        };
        let token = ctx.step(challenge, None).map_err(gss_error)?;
        let complete = ctx.is_complete();
        if complete
            && !ctx
                .flags()
                .map_err(gss_error)?
                .contains(CtxFlags::GSS_C_MUTUAL_FLAG)
        {
            return Err(Error::authentication(
                "GSSAPI mutual authentication required".into(),
            ));
        }
        Ok(Step {
            token: token.map(|bytes| bytes.to_vec()),
            complete,
        })
    }
}

fn gss_error(error: libgssapi::error::Error) -> Error {
    Error::authentication(format!("GSSAPI authentication failed: {error}").into())
}
