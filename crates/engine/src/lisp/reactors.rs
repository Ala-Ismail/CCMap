//! Command observers are local to a drawing. Commands inside (command ...) are
//! reported in order after the outer evaluator releases its environment.
use super::{Ctx, LispError, Machine, Session, Sym, Value, eval::Flow};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Registry {
    next: i32,
    by_doc: HashMap<u64, Vec<Subscription>>,
    pending: Vec<(u64, i32, Sym, String)>,
    pub(super) dispatching: bool,
}

struct Subscription {
    id: i32,
    data: Value,
    callbacks: Vec<(Sym, Sym)>,
}

const EVENTS: [&str; 4] = [":VLR-COMMANDWILLSTART", ":VLR-COMMANDENDED", ":VLR-COMMANDCANCELLED", ":VLR-COMMANDFAILED"];

pub(super) fn register(ctx: &mut Ctx<'_>, args: Vec<Value>) -> Result<Flow, LispError> {
    let [data, pairs] = args.as_slice() else { return Err(super::builtins::args_err(args.len() < 2)) };
    let mut callbacks = Vec::new();
    let mut rest = pairs.clone();
    while !rest.is_nil() {
        let pair = rest.car();
        let (Value::Sym(event), Value::Sym(callback)) = (pair.car(), pair.cdr()) else {
            return Err(LispError::bad_arg("command reactor event pair", &pair));
        };
        if !EVENTS.contains(&event.name()) || callbacks.iter().any(|(e, _)| e == &event) {
            return Err(LispError::new("unknown or duplicate command reactor event"));
        }
        callbacks.push((event, callback));
        rest = rest.cdr();
    }
    if callbacks.is_empty() {
        return Err(LispError::new("expected command reactor events"));
    }
    let uid = ctx.s.state().map_err(|e| LispError::new(e.to_string()))?.uid;
    let registry = &mut ctx.s.lisp.reactors;
    let subs = registry.by_doc.entry(uid).or_default();
    if subs.len() >= 128 {
        return Err(LispError::new("too many command reactors"));
    }
    registry.next = registry.next.checked_add(1).ok_or_else(|| LispError::new("reactor id limit"))?;
    let id = registry.next;
    subs.push(Subscription { id, data: data.clone(), callbacks });
    Ok(Flow::Value(Value::Int(id)))
}

fn access(ctx: &mut Ctx<'_>, args: Vec<Value>, remove: bool) -> Result<Flow, LispError> {
    let [id] = args.as_slice() else { return Err(super::builtins::args_err(args.is_empty())) };
    let Value::Int(id) = id else { return Err(LispError::bad_arg("reactor id", id)) };
    let uid = ctx.s.state().map_err(|e| LispError::new(e.to_string()))?.uid;
    if let Some(subs) = ctx.s.lisp.reactors.by_doc.get_mut(&uid)
        && let Some(i) = subs.iter().position(|s| s.id == *id)
    {
        return Ok(Flow::Value(if remove { Value::Int(subs.remove(i).id) } else { subs[i].data.clone() }));
    }
    Ok(Flow::Value(Value::Nil))
}

pub(super) fn remove(ctx: &mut Ctx<'_>, args: Vec<Value>) -> Result<Flow, LispError> {
    access(ctx, args, true)
}
pub(super) fn data(ctx: &mut Ctx<'_>, args: Vec<Value>) -> Result<Flow, LispError> {
    access(ctx, args, false)
}

impl Session {
    pub(super) fn forget_reactors(&mut self) {
        self.lisp.reactors.by_doc.retain(|uid, _| self.docs.iter().any(|d| d.uid == *uid));
    }

    pub(crate) fn notify_command(&mut self, uid: u64, name: &str, event: &str) {
        let reg = &mut self.lisp.reactors;
        if reg.dispatching {
            return;
        }
        let Some(subs) = reg.by_doc.get(&uid) else { return };
        for sub in subs {
            if let Some((_, f)) = sub.callbacks.iter().find(|(e, _)| e.name() == event) {
                if reg.pending.len() >= 4096 {
                    self.echo("Command reactor queue full".to_string());
                    break;
                }
                reg.pending.push((uid, sub.id, f.clone(), name.to_ascii_uppercase()));
            }
        }
        self.dispatch_reactors();
    }

    pub(super) fn dispatch_reactors(&mut self) {
        if self.lisp.active || self.lisp.reactors.dispatching || self.lisp.reactors.pending.is_empty() {
            return;
        }
        self.lisp.reactors.dispatching = true;
        let saved = self.lisp_last.take();
        for (uid, id, sym, command) in std::mem::take(&mut self.lisp.reactors.pending) {
            if self.state().ok().map(|st| st.uid) != Some(uid)
                || !self.lisp.reactors.by_doc.get(&uid).is_some_and(|subs| subs.iter().any(|s| s.id == id))
            {
                continue;
            }
            let Some(f @ Value::Func(_)) = self.lisp.envs.get(&uid).map(|env| env.get(sym.name())) else {
                self.echo(format!("Unknown command reactor callback: {}", sym.name()));
                continue;
            };
            let args = vec![Value::Int(id), Value::list([Value::str(&command)])];
            if let Err(e) = self.lisp_start(Machine::calling(f, args), false, true, Vec::new(), sym.name().to_string(), false) {
                self.echo(e.to_string());
            }
        }
        self.lisp_last = saved;
        self.lisp.reactors.dispatching = false;
    }
}
