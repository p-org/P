//! Shows why a property has the value it has: which values of its variables decide it, and what
//! the fields that it reads contain.

use p_ir::p_sema::hir::{CollectionOp, QueryOp};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, CastKind};
use smol_str::SmolStr;

use super::eval::{Env, Eval, Stop, Val};
use super::{Body, Ex, Over};
use crate::code::{Code, CodeConst};
use crate::value::StringInterner;

/// The values that decide `body`, by name: variables first, then what was read.
pub(super) fn why<'a>(eval: &mut Eval<'a>, body: &'a Body, env: &mut Env) -> Vec<(String, String)> {
    let mut out = Out::default();
    eval.restart(&body.slots);
    walk(eval, &body.ex, env, true, &mut out);
    let mut all = instances(eval);
    all.append(&mut out.variables);
    for read in out.reads {
        if !all.contains(&read) {
            all.push(read);
        }
    }
    all
}

/// Which instance was read of each spec that the test checks several times or as `S in M`: its
/// parameters, or its name if there are none.
fn instances(eval: &mut Eval) -> Vec<(String, String)> {
    let mut all = Vec::new();
    for at in eval.instances.clone() {
        let monitor = &eval.rt.monitors[at];
        let kind = &eval.rt.code.machines[monitor.machine_id as usize];
        let name = eval.spec_name(monitor.machine_id);
        // Such a spec has not seen everything that the property may speak of.
        if let Some(module) = &eval.rt.code.plans[eval.rt.plan_idx].monitors[at].within {
            all.push((kind.name.to_string(), format!("{name} in {module}")));
        } else if name != kind.name && kind.param_count == 0 {
            all.push((kind.name.to_string(), name.clone()));
        }
        if name == kind.name {
            continue;
        }
        for (field, value) in kind
            .fields
            .iter()
            .zip(&monitor.fields)
            .take(kind.param_count)
        {
            let value = eval.show(&Val::Value(value.clone()));
            all.push((format!("{name}.{}", field.name), value));
        }
    }
    all
}

#[derive(Default)]
struct Out {
    variables: Vec<(String, String)>,
    reads: Vec<(String, String)>,
}

/// `outer` is false inside a pure function, whose parameters mean nothing to the reader.
fn walk<'a>(eval: &mut Eval<'a>, ex: &'a Ex, env: &mut Env, outer: bool, out: &mut Out) {
    match ex {
        Ex::Quant(q) => {
            let found = eval.plan(q).and_then(|plan| {
                eval.each(
                    &plan.binders,
                    env,
                    &mut |eval, env| match eval.truth(&q.body, env) {
                        Ok(value) => Ok(value != q.forall),
                        Err(Stop::Failed(_)) => Ok(true),
                        Err(stop) => Err(stop),
                    },
                )
            });
            if !matches!(found, Ok(true)) {
                return;
            }
            for slot in q.vars.iter().map(|v| v.slot) {
                let value = eval.show(&env[slot].clone());
                out.variables.push((eval.names[slot].to_string(), value));
            }
            walk(eval, &q.body, env, outer, out);
        }
        Ex::Query(q) if q.op != QueryOp::Build => {
            reads(eval, ex, env, outer, out);
            let found =
                eval.each_element(q, env, &mut |eval, env| match eval.truth(&q.body, env) {
                    Ok(value) => Ok(q.op.is_decided_by(value)),
                    Err(Stop::Failed(_)) => Ok(true),
                    Err(stop) => Err(stop),
                });
            if !matches!(found, Ok(true)) {
                return;
            }
            for slot in [Some(q.item), q.value].into_iter().flatten() {
                let value = eval.show(&env[slot].clone());
                out.variables.push((eval.names[slot].to_string(), value));
            }
            walk(eval, &q.body, env, outer, out);
        }
        Ex::Not(a) => walk(eval, a, env, outer, out),
        Ex::Bin(op @ (BinOp::And | BinOp::Or | BinOp::Implies), a, b) => {
            walk(eval, a, env, outer, out);
            let decided = match eval.truth(a, env) {
                Ok(value) => value == (*op == BinOp::Or),
                Err(_) => true,
            };
            if !decided {
                walk(eval, b, env, outer, out);
            }
        }
        Ex::If(parts) => {
            let [c, a, b] = &**parts;
            walk(eval, c, env, outer, out);
            if let Ok(value) = eval.truth(c, env) {
                walk(eval, if value { a } else { b }, env, outer, out);
            }
        }
        Ex::Call(f, args) => {
            reads(eval, ex, env, outer, out);
            // Deeper calls have nothing to say that a reader could follow.
            if eval.calls < 10
                && let Ok(mut inner) = eval.frame_of(*f, args.iter().map(Some), env)
            {
                eval.inside(*f, |eval, body| {
                    walk(eval, body, &mut inner, false, out);
                });
            }
        }
        _ => reads(eval, ex, env, outer, out),
    }
}

/// Notes the fields and states that a condition reads.
fn reads<'a>(eval: &mut Eval<'a>, ex: &'a Ex, env: &mut Env, outer: bool, out: &mut Out) {
    if !outer {
        return;
    }
    let state_of = match ex {
        Ex::MachineField { .. }
        | Ex::SpecField { .. }
        | Ex::Index(_, _)
        | Ex::Param(_)
        | Ex::Captured(..) => {
            if let Ok(value) = eval.value(ex, env) {
                let name = eval.text(ex);
                out.reads.push((name, eval.show(&Val::Value(value))));
                return;
            }
            None
        }
        Ex::Call(f, _) if eval.properties.pures[*f].is_const => {
            if let Ok(value) = eval.value(ex, env) {
                let name = eval.properties.pures[*f].name.to_string();
                out.reads.push((name, eval.show(&Val::Value(value))));
            }
            return;
        }
        Ex::InState(a, _, _) => eval.value(a, env).ok().and_then(|v| {
            let m = eval.machine(&v)?;
            Some((eval.text(a), m.machine_id, m.state))
        }),
        // Its variables have no value here.
        Ex::Query(q) => {
            q.over.each(&mut |part| reads(eval, part, env, outer, out));
            return;
        }
        Ex::SpecInState(spec, _) => {
            (eval.monitor(*spec)).map(|m| (eval.spec_name(*spec), *spec, m.state))
        }
        _ => None,
    };
    if let Some((name, kind, state)) = state_of {
        let state = &eval.rt.code.machines[kind as usize].states[state as usize].name;
        out.reads
            .push((format!("state of {name}"), state.to_string()));
    }
    ex.each_child(&mut |c| {
        if !matches!(c, Ex::Quant(_)) {
            reads(eval, c, env, outer, out);
        }
    });
}

/// A part of an operator or of a method call: in parentheses if it has an operator itself.
fn part(eval: &Eval, ex: &Ex) -> String {
    match ex {
        Ex::Bin(..)
        | Ex::SameMessage(..)
        | Ex::Before(..)
        | Ex::SameState(..)
        | Ex::IsEvent(..)
        | Ex::IsKind(..)
        | Ex::InState(..)
        | Ex::SpecInState(..)
        | Ex::Targets(..)
        | Ex::SentBy(..)
        | Ex::Sent(_)
        | Ex::Unsent(_)
        | Ex::Inflight(_)
        | Ex::Received(_)
        | Ex::Collection(CollectionOp::Concat | CollectionOp::With(_), _, _) => {
            format!("({})", text(eval, ex))
        }
        // An option that holds a value looks like the value.
        Ex::Collection(CollectionOp::Some, _, value) => part(eval, &value[0]),
        _ => text(eval, ex),
    }
}

/// `ex` as it could stand in the source.
pub(super) fn text(eval: &Eval, ex: &Ex) -> String {
    let code: &Code = &eval.rt.code;
    let text = |ex: &Ex| text(eval, ex);
    let list = |es: &[Ex]| es.iter().map(text).collect::<Vec<_>>().join(", ");
    let part = |ex: &Ex| part(eval, ex);
    let method = |name: &str, es: &[Ex]| format!("{}.{name}({})", part(&es[0]), list(&es[1..]));
    let kind = |id: &u32| code.machines[*id as usize].name.as_str();
    let field =
        |of: &u32, at: &u16| (code.machines[*of as usize].fields[*at as usize].name).as_str();
    match ex {
        Ex::Const(CodeConst::Null) => "null".to_string(),
        Ex::Const(c) => c.to_value().format_display(&StringInterner::new(), code),
        Ex::Str(s) => format!("\"{s}\""),
        Ex::Default(PType::Option(_)) => "none".to_string(),
        Ex::Default(PType::Seq(_)) => "[]".to_string(),
        Ex::Default(PType::Set(_) | PType::Map(_, _)) => "{}".to_string(),
        Ex::Default(_) => "default(..)".to_string(),
        Ex::Local(slot) => eval
            .names
            .get(*slot)
            .map_or("?", SmolStr::as_str)
            .to_string(),
        Ex::Param(slot) => code.global_params[*slot as usize].name.to_string(),
        Ex::Captured(_, _, name) => name.to_string(),
        Ex::DefinedBy(open, _) => format!("define {}", code.funs[*open as usize].name),
        Ex::Call(f, _) if eval.properties.pures[*f].is_const => {
            eval.properties.pures[*f].name.to_string()
        }
        Ex::MachineField {
            base,
            kind,
            field: at,
            ..
        } => format!("{}.{}", text(base), field(kind, at)),
        Ex::SpecField { spec, field: at } => {
            format!("{}.{}", eval.spec_name(*spec), field(spec, at))
        }
        // `e.n` stands for `e.payload.n`.
        Ex::Payload(m) => format!("{}.payload", text(m)),
        Ex::Item(base, _, name) => match &**base {
            Ex::Payload(m) => format!("{}.{name}", text(m)),
            base => format!("{}.{name}", part(base)),
        },
        Ex::Index(a, b) => format!("{}[{}]", part(a), text(b)),
        Ex::Keys(a) => format!("keys({})", text(a)),
        Ex::Values(a) => format!("values({})", text(a)),
        Ex::Size(a) => format!("sizeof({})", text(a)),
        Ex::Tuple(es) | Ex::NamedTuple(_, es) => format!("({})", list(es)),
        Ex::Collection(op, ty, es) => match (op, ty) {
            (CollectionOp::Literal, PType::Map(_, _)) => {
                let entries: Vec<String> = (es.as_chunks::<2>().0.iter())
                    .map(|[key, value]| format!("{}: {}", text(key), text(value)))
                    .collect();
                format!("{{{}}}", entries.join(", "))
            }
            (CollectionOp::Literal, PType::Set(_)) => format!("{{{}}}", list(es)),
            (CollectionOp::Literal, _) => format!("[{}]", list(es)),
            (CollectionOp::Get | CollectionOp::Find, _) => method("get", es),
            (CollectionOp::KeySet, _) => method("keys", es),
            (CollectionOp::Last, _) => method("last", es),
            (CollectionOp::With(place), PType::NamedTuple(fields)) => {
                let (record, value) = (part(&es[0]), text(&es[1]));
                format!("{record} with ({} = {value})", fields[*place].0)
            }
            (CollectionOp::With(_), _) => format!("{} with (..)", part(&es[0])),
            (CollectionOp::Contains, _) => method("contains", es),
            (CollectionOp::Some, _) => text(&es[0]),
            (CollectionOp::Value, _) => method("value", es),
            (CollectionOp::ValueOr, _) => method("getOr", es),
            (CollectionOp::Concat, _) => format!("{} + {}", part(&es[0]), part(&es[1])),
            (CollectionOp::Slice, _) => method("slice", es),
            (CollectionOp::IndexOf, _) => method("indexOf", es),
            (CollectionOp::Sum, _) => method("sum", es),
            (CollectionOp::Least, _) => method("min", es),
            (CollectionOp::Greatest, _) => method("max", es),
            (CollectionOp::Union, _) => method("union", es),
            (CollectionOp::Intersect, _) => method("intersect", es),
            (CollectionOp::Difference, _) => method("difference", es),
            (CollectionOp::IsSubset, _) => method("isSubsetOf", es),
            (CollectionOp::Min, _) => format!("min({})", list(es)),
            (CollectionOp::Max, _) => format!("max({})", list(es)),
            (CollectionOp::Abs, _) => format!("abs({})", list(es)),
        },
        Ex::Format(template, _) => format!("format(\"{template}\", ..)"),
        Ex::Call(f, args) => format!("{}({})", eval.properties.pures[*f].name, list(args)),
        Ex::If(parts) => {
            let [c, a, b] = &**parts;
            format!("(if ({}) {} else {})", text(c), text(a), text(b))
        }
        Ex::Not(a) => format!("!{}", part(a)),
        Ex::Neg(a) => format!("-{}", part(a)),
        Ex::Bin(op, a, b) => format!("{} {} {}", part(a), symbol(*op), part(b)),
        Ex::SameMessage(a, b) => format!("{} == {}", text(a), text(b)),
        Ex::Before(a, b) => format!("{} before {}", text(a), text(b)),
        Ex::SameState(a, b) => format!("stateOf({}) == stateOf({})", text(a), text(b)),
        Ex::Cast(a, CastKind::As, _) => format!("({} as ..)", text(a)),
        Ex::Cast(a, CastKind::To, _) => format!("({} to ..)", text(a)),
        Ex::IsEvent(a, event) => format!("{} is {}", text(a), code.event_name(*event)),
        Ex::IsKind(a, id) => format!("{} is {}", text(a), kind(id)),
        Ex::InState(a, id, state) => format!("{} is {}", text(a), state_name(code, *id, *state)),
        Ex::SpecInState(id, state) => {
            format!(
                "{} is {}",
                eval.spec_name(*id),
                state_name(code, *id, *state)
            )
        }
        Ex::Targets(a, b) => format!("{} targets {}", text(a), text(b)),
        Ex::SentBy(a, b) => format!("{} sentBy {}", text(a), text(b)),
        Ex::Sent(a) => format!("sent {}", text(a)),
        Ex::Unsent(a) => format!("unsent {}", text(a)),
        Ex::Inflight(a) => format!("inflight {}", text(a)),
        Ex::Received(a) => format!("received {}", text(a)),
        Ex::Quant(q) => format!("({} .. )", if q.forall { "forall" } else { "exists" }),
        Ex::Query(q) => {
            let mut vars = text(&Ex::Local(q.item));
            if let Some(value) = q.value {
                vars = format!("{vars}, {}", text(&Ex::Local(value)));
            }
            let over = match &q.over {
                Over::Elements(all) => format!("{vars} in {}", part(all)),
                Over::Range(low, high) => format!("{vars} in {} ..< {}", part(low), part(high)),
            };
            let body = text(&q.body);
            match (q.op, &q.ty) {
                (QueryOp::All, _) => format!("(forall ({over}) :: {body})"),
                (QueryOp::Any, _) => format!("(exists ({over}) :: {body})"),
                (QueryOp::Build, ty) => {
                    let cond =
                        (q.cond.as_ref()).map_or(String::new(), |c| format!(" if {}", text(c)));
                    let all = format!("{body} for {over}{cond}");
                    match ty {
                        PType::Seq(_) => format!("[{all}]"),
                        _ => format!("{{{all}}}"),
                    }
                }
            }
        }
    }
}

fn state_name(code: &Code, machine: u32, state: u32) -> &str {
    &code.machines[machine as usize].states[state as usize].name
}

fn symbol(op: BinOp) -> &'static str {
    match op {
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Lt => "<",
        BinOp::Gt => ">",
        BinOp::Le => "<=",
        BinOp::Ge => ">=",
        BinOp::In => "in",
        BinOp::Precedes => "before",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::And => "&&",
        BinOp::Or => "||",
        BinOp::Implies => "==>",
        BinOp::Iff => "<==>",
    }
}
