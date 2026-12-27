//! Opt-in plain text paste. Recognition runs without evaluating user code.
//! Only a matching paste can pass its text to a function in the owning drawing.
use super::{Ctx, LispError, Machine, Session, Sym, Value, eval::Flow};

pub(super) struct Handler {
    id: i32,
    pattern: regex::Regex,
    callback: Sym,
}

pub(super) fn register(ctx: &mut Ctx<'_>, args: Vec<Value>) -> Result<Flow, LispError> {
    let [Value::Str(pattern), Value::Sym(callback)] = args.as_slice() else {
        return Err(LispError::new("expected a paste pattern and a function symbol"));
    };
    if pattern.len() > 4096 || !matches!(ctx.env.get(callback.name()), Value::Func(_)) {
        return Err(LispError::new("invalid paste pattern or callback"));
    }
    let pattern = regex::RegexBuilder::new(pattern).size_limit(1 << 20).build().map_err(|e| LispError::new(e.to_string()))?;
    let id = ctx.s.lisp.next_paste.checked_add(1).ok_or_else(|| LispError::new("paste handler limit"))?;
    ctx.s.lisp.next_paste = id;
    ctx.env.paste = Some(Handler { id, pattern, callback: callback.clone() });
    Ok(Flow::Value(Value::Int(id)))
}

pub(super) fn remove(ctx: &mut Ctx<'_>, args: Vec<Value>) -> Result<Flow, LispError> {
    let [Value::Int(id)] = args.as_slice() else { return Err(LispError::new("expected paste handler id")) };
    let found = ctx.env.paste.as_ref().is_some_and(|p| p.id == *id);
    if found {
        ctx.env.paste = None;
    }
    Ok(Flow::Value(Value::bool(found)))
}

impl Session {
    fn text_handler(&self) -> Option<&Handler> {
        self.lisp.envs.get(&self.state().ok()?.uid)?.paste.as_ref()
    }

    /// Registration ids are unique across drawings and reloads in this session.
    pub fn paste_handler_id(&self) -> Option<i32> {
        self.text_handler().map(|p| p.id)
    }

    pub fn matching_paste_handler(&self, text: &str) -> Option<i32> {
        if self.lisp.active || self.running.is_some() || text.len() > 1 << 20 || text.is_empty() {
            return None;
        }
        self.text_handler().filter(|p| p.pattern.is_match(text)).map(|p| p.id)
    }

    pub fn run_text_paste(&mut self, id: i32, text: &str) -> crate::Result<()> {
        if self.matching_paste_handler(text) != Some(id) {
            return Ok(());
        }
        let Some(handler) = self.text_handler() else { return Ok(()) };
        let f = self.lisp_var(handler.callback.name());
        if !matches!(f, Value::Func(_)) {
            return Err(crate::EngineError::Other("Paste function is unavailable".into()));
        }
        self.lisp_start(Machine::calling(f, vec![Value::str(text)]), false, false, Vec::new(), "PASTECLIP".into(), false)?;
        Ok(())
    }
}
