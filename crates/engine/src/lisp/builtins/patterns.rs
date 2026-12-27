//! Bounded regex operations shared by the three LISP string functions.
use super::args::{R, arity, string};
use super::{Ctx, Flow, LispError, Value, charge_bytes, check_string_len};
use std::sync::Arc;

// Report parsers use the same set of patterns on every line. Keep compiled
// expressions only until the routine ends, never the searched text.
pub(crate) type PatternCache = std::collections::VecDeque<(Arc<str>, Arc<str>, Arc<Regex>)>;
use regex::{Regex, RegexBuilder};

fn limit() -> LispError {
    LispError::new("regular expression work limit exceeded")
}

fn compile(ctx: &mut Ctx<'_>, a: &[Value], n: usize) -> Result<(Arc<Regex>, bool), LispError> {
    arity(a, n, n + 1)?;
    let pattern = string(&a[0])?;
    let flags = a.get(n).map(string).transpose()?.unwrap_or_default();
    if pattern.len() > 8192 || flags.len() > 16 {
        return Err(limit());
    }
    if !flags.chars().all(|c| matches!(c, 'i' | 'm' | 'g')) {
        return Err(LispError::new("expected regex flags i, m or g"));
    }
    let cache = &mut ctx.s.lisp.patterns;
    if let Some((_, _, re)) = cache.iter().find(|(p, f, _)| *p == pattern && *f == flags) {
        return Ok((re.clone(), flags.contains('g')));
    }
    let re = RegexBuilder::new(&pattern)
        .case_insensitive(flags.contains('i'))
        .multi_line(flags.contains('m'))
        .size_limit(2 << 20)
        .dfa_size_limit(2 << 20)
        .build()
        .map_err(|e| LispError::new(e.to_string()))?;
    let re = Arc::new(re);
    if cache.len() >= 24 {
        cache.pop_front();
    }
    cache.push_back((pattern, flags.clone(), re.clone()));
    Ok((re, flags.contains('g')))
}

// Repeated searches can rescan the entire suffix even for short matches.
fn spend(work: &mut usize, remaining: usize, groups: usize) -> Result<(), LispError> {
    *work = work.checked_sub(remaining + groups * 256).ok_or_else(limit)?;
    Ok(())
}

fn matches(ctx: &mut Ctx<'_>, a: &[Value], all: bool) -> R {
    let (re, _) = compile(ctx, a, 2)?;
    let text = string(&a[1])?;
    let mut rows = Vec::new();
    let mut work = 128 << 20;
    let mut at = 0;
    for caps in re.captures_iter(&text) {
        spend(&mut work, text.len() - at, caps.len())?;
        let mut row = Vec::with_capacity(caps.len());
        for m in caps.iter() {
            row.push(if let Some(m) = m {
                charge_bytes(m.len())?;
                Value::str(m.as_str())
            } else {
                Value::Nil
            });
        }
        if !all {
            return Ok(Value::list(row));
        }
        rows.push(Value::list(row));
        if let Some(m) = caps.get(0) {
            at = m.end();
        }
    }
    Ok(Value::list(rows))
}

pub(super) fn first(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    matches(ctx, &a, false).map(Flow::Value)
}
pub(super) fn findall(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    matches(ctx, &a, true).map(Flow::Value)
}

fn push(out: &mut String, s: &str) -> Result<(), LispError> {
    check_string_len(out.len() + s.len())?;
    out.push_str(s);
    Ok(())
}

pub(super) fn replace(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    let (re, global) = compile(ctx, &a, 3)?;
    let replacement = string(&a[1])?;
    let text = string(&a[2])?;
    let mut out = String::new();
    let mut at = 0;
    let mut work = 128 << 20;
    for caps in re.captures_iter(&text) {
        spend(&mut work, text.len() - at + replacement.len(), caps.len())?;
        let Some(m) = caps.get(0) else { break };
        push(&mut out, &text[at..m.start()])?;
        // Expand one capture at a time so a large replacement cannot bypass the string cap.
        let mut tail = replacement.as_ref();
        while let Some((prefix, rest)) = tail.split_once('$') {
            push(&mut out, prefix)?;
            match rest.as_bytes().first() {
                Some(b'$') => {
                    push(&mut out, "$")?;
                    tail = &rest[1..];
                }
                Some(b'0'..=b'9') => {
                    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                    if let Some(group) = rest[..digits].parse::<usize>().ok().and_then(|i| caps.get(i)) {
                        push(&mut out, group.as_str())?;
                    }
                    tail = &rest[digits..];
                }
                _ => {
                    push(&mut out, "$")?;
                    tail = rest;
                }
            }
        }
        push(&mut out, tail)?;
        at = m.end();
        if !global {
            break;
        }
    }
    push(&mut out, &text[at..])?;
    Ok(Flow::Value(Value::str(&out)))
}
