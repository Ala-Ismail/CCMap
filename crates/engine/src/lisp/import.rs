//! Drawing-local helpers for scripted imports.
use super::{Ctx, LispError, Value, eval::Flow};
use cadcraft_doc::{Drawing, Handle, RawTag, foreign::ForeignObject};
use std::sync::Arc;

type ResultValue = Result<Flow, LispError>;

pub(super) struct Edit {
    pub doc: Arc<Drawing>,
    pub selection: Vec<Handle>,
}

pub(super) fn begin(ctx: &mut Ctx<'_>, args: Vec<Value>) -> ResultValue {
    if !args.is_empty() || ctx.env.edit.is_some() || ctx.s.running.is_some() {
        return Err(LispError::new("expected a new drawing edit at command level"));
    }
    let state = ctx.s.state().map_err(|e| LispError::new(e.to_string()))?;
    ctx.env.edit = Some(Edit { doc: state.doc.clone(), selection: state.selection.clone() });
    Ok(Flow::Value(Value::t()))
}

pub(super) fn commit(ctx: &mut Ctx<'_>, args: Vec<Value>) -> ResultValue {
    if !args.is_empty() || ctx.s.running.is_some() || ctx.env.edit.take().is_none() {
        return Err(LispError::new("no complete drawing edit to commit"));
    }
    Ok(Flow::Value(Value::t()))
}

/// Definition space corners relative to the insertion base, before scale or rotation.
pub(super) fn bounds(ctx: &mut Ctx<'_>, args: Vec<Value>) -> ResultValue {
    let [Value::Str(name)] = args.as_slice() else { return Err(LispError::new("expected a block name")) };
    let d = ctx.s.doc().map_err(|e| LispError::new(e.to_string()))?;
    if let Some(b) = d.block(name)
        && let Some(bb) = b
            .entities
            .iter()
            .filter(|e| !matches!(e.kind, cadcraft_doc::EntityKind::AttDef(_)))
            .map(|e| crate::select::bounds_of(d, e, None))
            .reduce(|a, b| a.union(&b))
        && !bb.is_empty()
    {
        return Ok(Flow::Value(Value::list([bb.min, bb.max].map(|v| Value::point(&[v.x - b.base.x, v.y - b.base.y])))));
    }
    Ok(Flow::Value(Value::Nil))
}

pub(super) fn chunks(args: &[Value]) -> Result<Value, LispError> {
    let [Value::Str(text), Value::Int(n)] = args else { return Err(LispError::new("expected text and byte limit")) };
    if !(4..=65535).contains(n) {
        return Err(LispError::new("invalid byte limit"));
    }
    let mut rest = text.as_ref();
    let mut parts = Vec::new();
    super::value::charge_bytes(text.len())?;
    while !rest.is_empty() {
        let end = rest.floor_char_boundary((*n as usize).min(rest.len()));
        parts.push(Value::str(&rest[..end]));
        rest = &rest[end..];
    }
    Ok(Value::list(parts))
}

// Names and values are hex encoded to keep dictionary keys and XRECORD text
// independent of the drawing's code page and DXF string escapes.
fn hex(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for byte in s.bytes() {
        let _ = write!(out, "{byte:02X}");
    }
    out
}

fn key(args: &[Value]) -> Result<String, LispError> {
    let [Value::Str(dict), Value::Str(field), ..] = args else { return Err(LispError::new("expected dictionary and key strings")) };
    if dict.is_empty() || field.is_empty() || dict.len() + field.len() > 96 {
        return Err(LispError::new("invalid drawing data name"));
    }
    Ok(format!("LISP_CADCRAFT_DATA_1_{}_{}", hex(&dict.to_ascii_uppercase()), hex(&field.to_ascii_uppercase())))
}

pub(super) fn get(ctx: &mut Ctx<'_>, args: Vec<Value>) -> ResultValue {
    if args.len() > 3 {
        return Err(LispError::new("too many arguments"));
    }
    let k = key(&args)?;
    let d = ctx.s.doc().map_err(|e| LispError::new(e.to_string()))?;
    let f = &d.foreign;
    let value = f
        .dictionary
        .iter()
        .find(|(name, _)| name == &k)
        .and_then(|(_, h)| f.objects.iter().find(|o| o.handle == *h && o.kind == "XRECORD"))
        .and_then(|o| o.tags.iter().find(|t| t.code == 1))
        .and_then(|t| {
            let s = &t.value;
            if s.len() > 241 || !s.is_ascii() {
                return None;
            }
            match s.get(..1)? {
                "S" => {
                    let bytes = s.as_bytes()[1..]
                        .chunks(2)
                        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
                        .collect::<Option<Vec<_>>>()?;
                    Some(Value::str(&String::from_utf8(bytes).ok()?))
                }
                "I" => s[1..].parse().ok().map(Value::Int),
                "R" => s[1..].parse::<f64>().ok().filter(|n| n.is_finite()).map(Value::Real),
                _ => None,
            }
        });
    Ok(Flow::Value(value.or_else(|| args.get(2).cloned()).unwrap_or_default()))
}

fn unused(d: &mut Drawing) -> Handle {
    loop {
        let h = d.new_handle();
        if !d.foreign.targets.contains_key(&h) && !d.foreign.objects.iter().any(|o| o.handle == h) {
            return h;
        }
    }
}

pub(super) fn put(ctx: &mut Ctx<'_>, args: Vec<Value>) -> ResultValue {
    let k = key(&args)?;
    let [_, _, v] = args.as_slice() else { return Err(LispError::new("expected one drawing data value")) };
    let value = match v {
        Value::Str(s) if s.len() <= 120 => format!("S{}", hex(s)),
        Value::Int(n) => format!("I{n}"),
        Value::Real(n) if n.is_finite() => format!("R{n}"),
        _ => return Err(LispError::new("expected a number or string of at most 120 bytes")),
    };
    let d = ctx.s.doc_mut().map_err(|e| LispError::new(e.to_string()))?;
    if let Some((_, h)) = d.foreign.dictionary.iter().find(|(name, _)| name == &k).cloned() {
        let slot = Arc::make_mut(&mut d.foreign)
            .objects
            .iter_mut()
            .find(|o| o.handle == h && o.kind == "XRECORD")
            .and_then(|o| o.tags.iter_mut().find(|t| t.code == 1))
            .ok_or_else(|| LispError::new("invalid drawing data record"))?;
        slot.value = value;
    } else {
        let root = d.foreign.targets.iter().find(|(_, key)| key.0 == "NOD" && key.1.is_empty()).map(|(h, _)| *h).unwrap_or_else(|| unused(d));
        let h = unused(d);
        let f = Arc::make_mut(&mut d.foreign);
        f.targets.insert(root, ("NOD".into(), String::new()));
        f.dictionary.push((k, h));
        let tags = [(5, h.hex()), (330, root.hex()), (100, "AcDbXrecord".into()), (280, "1".into()), (1, value)]
            .map(|(code, value)| RawTag { code, value })
            .to_vec();
        f.objects.push(ForeignObject { handle: h, kind: "XRECORD".into(), tags });
    }
    Ok(Flow::Value(v.clone()))
}
