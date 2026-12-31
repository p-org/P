//! `send` and `send all`.

use p_diag::{Diagnostic, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{BinOp, Expr, QuantKind};

use crate::check::{BodyChecker, is_null_event_expr};
use crate::desugar::{binary, block};
use crate::env::alloc_var;
use crate::hir::{
    EVENT_HALT, EventId, HirExpr, HirExprKind, HirLoopInvariant, HirStmt, IsTarget, ReadOnly,
    VarId, VarRole,
};
use crate::ty::{PType, allowed_permissions, format_type, is_assignable_from};

impl BodyChecker<'_> {
    #[inline(never)]
    pub(crate) fn check_send(
        &mut self,
        is_ghost: bool,
        to_all: bool,
        target: &Expr,
        event: &Expr,
        args: &[Expr],
        span: Span,
    ) -> Result<HirStmt, StrictAbort> {
        if self.owner_is_monitor() {
            self.diag.report(
                Diagnostic::error(span, "'send' is not allowed inside a spec/scenario monitor")
                    .with_code(codes::E_SPEC_PURITY),
            )?;
            let _ = self.check_expr(target)?;
            let _ = self.check_expr(event)?;
            self.check_payload(args, Some(&PType::Error))?;
            return Ok(HirStmt::Error(span));
        }
        let (target, machine) = if to_all {
            self.check_targets(target)?
        } else {
            let target = self.check_expr(target)?;
            if matches!(target.kind, HirExprKind::Null) {
                self.diag.report(
                    Diagnostic::error(target.span, "cannot send to literal 'null' target")
                        .with_code(codes::E_NULL_TARGET),
                )?;
            } else if !target.ty.is_error() {
                self.check_assignable(&PType::Machine, &target.ty, target.span)?;
            }
            let ty = target.ty.clone();
            (target, ty)
        };
        let hev = self.check_expr(event)?;
        if !hev.ty.is_error() {
            if is_null_event_expr(&hev) {
                self.diag.report(
                    Diagnostic::error(hev.span, "cannot send 'null' event")
                        .with_code(codes::E_TYPE_MISMATCH),
                )?;
            } else {
                // In `send eGo, m;`, one error about the order is enough.
                let is_machine = matches!(hev.ty, PType::Machine | PType::NamedMachine(_));
                if !is_machine || machine != PType::Event {
                    self.check_assignable(&PType::Event, &hev.ty, hev.span)?;
                }
            }
        }
        let payload = self.payload_of_event(&hev);
        let hargs = self.check_payload(args, payload.as_ref())?;
        if let HirExprKind::EventRef(eid) = hev.kind {
            let payload = self.prog.events[eid.0 as usize].payload.clone();
            self.validate_payload_types(&payload, &hargs, span)?;

            // Check target permission allows this event (unless target is generic `machine`
            // or event is `halt`).
            if eid != EVENT_HALT
                && machine.is_permission()
                && let Some(perms) = allowed_permissions(&machine, self.prog)
                && !perms.contains(&eid)
            {
                let ev_name = self.prog.events[eid.0 as usize].name.clone();
                let t_name = format_type(&machine, self.prog);
                self.diag.report(
                    Diagnostic::error(
                        span,
                        format!(
                            "event '{ev_name}' is not in the receivable set of target type '{t_name}'"
                        ),
                    )
                    .with_code(codes::E_UNDECLARED_SEND),
                )?;
            }
            self.check_sends_list(eid, span)?;
        }
        self.prog.funs[self.fid.0 as usize].caps.can_send = true;
        if to_all {
            return Ok(match machine {
                PType::Error => HirStmt::Error(span),
                _ => self.send_all(target, machine, hev, hargs, span),
            });
        }
        Ok(HirStmt::Send {
            is_ghost,
            target,
            event: hev,
            args: hargs,
            span,
        })
    }

    /// The targets of a `send all`, and the type of each.
    fn check_targets(&mut self, targets: &Expr) -> Result<(HirExpr, PType), StrictAbort> {
        /// Written out, a collection does not say that its elements are machines.
        fn written_out(targets: &Expr) -> Option<PType> {
            let machines = Box::new(PType::Machine);
            match targets {
                Expr::Seq(..) => Some(PType::Seq(machines)),
                Expr::Set(..) => Some(PType::Set(machines)),
                Expr::Build { is_seq: false, .. } => Some(PType::Set(machines)),
                Expr::Build { .. } => Some(PType::Seq(machines)),
                Expr::If { then, other, .. } => written_out(then).filter(|_| {
                    // One that is not written out says it for both.
                    written_out(other).is_some()
                }),
                _ => None,
            }
        }
        let expected = match targets {
            // On its own, it says what machines it holds: `{n for n in nodes}`.
            Expr::Build { .. } => None,
            _ => written_out(targets),
        };
        let targets = self.check_expr_with(targets, expected.as_ref())?;
        let machine = match &targets.ty {
            PType::Error => PType::Error,
            PType::Seq(t) | PType::Set(t) if t.is_error() => PType::Error,
            PType::Seq(t) | PType::Set(t) if is_assignable_from(&PType::Machine, t, self.prog) => {
                (**t).clone()
            }
            ty => {
                let is_machine =
                    *ty != PType::Null && is_assignable_from(&PType::Machine, ty, self.prog);
                let found = format_type(ty, self.prog);
                let text =
                    format!("`send all` needs a set or a sequence of machines, found '{found}'");
                let mut error =
                    Diagnostic::error(targets.span, text).with_code(codes::E_TYPE_MISMATCH);
                match ty {
                    PType::Map(..) => {
                        error =
                            error.with_help("use its keys or its values: `m.keys()`, `m.values()`");
                    }
                    _ if is_machine => {
                        error = error.with_help("write `send` without `all` for one machine");
                    }
                    _ => {}
                }
                self.diag.report(error)?;
                PType::Error
            }
        };
        Ok((targets, machine))
    }

    /// One `send` for each target. The targets, the event and the payload are computed once.
    fn send_all(
        &mut self,
        targets: HirExpr,
        machine: PType,
        event: HirExpr,
        args: Vec<HirExpr>,
        span: Span,
    ) -> HirStmt {
        let mut out = Vec::new();
        // The loop computes its collection once in any case.
        let is_fixed = match &targets.kind {
            HirExprKind::PureCall { args, .. } => args.iter().all(is_fixed),
            _ => is_fixed(&targets),
        } && is_fixed(&event)
            && args.iter().all(is_fixed);
        let (targets, event, args) = if is_fixed {
            (targets, event, args)
        } else {
            let mut once = |name: &str, value: HirExpr| match value.kind {
                HirExprKind::EventRef(_) => value,
                _ => {
                    let (store, var) = self.store(name, value, false);
                    out.push(store);
                    var
                }
            };
            let targets = once("targets", targets);
            let event = once("event", event);
            let mut stored = Vec::new();
            for mut arg in args {
                // Each field by itself, because a proof needs one of them at a time.
                stored.push(match &mut arg.kind {
                    HirExprKind::NamedTuple(fields) => {
                        for (name, value) in fields {
                            let kind = HirExprKind::Null;
                            let (ty, span) = (value.ty.clone(), value.span);
                            let taken = std::mem::replace(value, HirExpr { kind, ty, span });
                            *value = once(name.as_str(), taken);
                        }
                        arg
                    }
                    _ => once("payload", arg),
                });
            }
            (targets, event, stored)
        };
        let target = alloc_var(
            self.prog,
            "target".into(),
            machine.clone(),
            false,
            VarRole::Local,
            self.owner,
            Span::DUMMY,
        );
        self.prog.vars[target.0 as usize].read_only = Some(ReadOnly::Loop);
        self.prog.funs[self.fid.0 as usize].locals.push(target);
        let invariants = match event.kind {
            HirExprKind::EventRef(eid) => self.sent_so_far(eid, &targets, &args, span),
            _ => Vec::new(),
        };
        out.push(HirStmt::Foreach {
            item: target,
            collection: targets.clone(),
            is_send_all: true,
            invariants,
            body: Box::new(HirStmt::Send {
                is_ghost: false,
                target: HirExpr {
                    kind: HirExprKind::Var(target),
                    ty: machine,
                    span: targets.span,
                },
                event,
                args,
                span,
            }),
            span,
        });
        block(out, span)
    }

    /// What a proof needs to know about the messages of the loop: which event they are, who sends
    /// them, to whom they go, and what they carry.
    fn sent_so_far(
        &mut self,
        event: EventId,
        targets: &HirExpr,
        args: &[HirExpr],
        span: Span,
    ) -> Vec<HirLoopInvariant> {
        let expr = |kind: HirExprKind, ty: PType| HirExpr { kind, ty, span };
        let var = |vid: VarId, ty: PType| expr(HirExprKind::Var(vid), ty);
        let bool_expr = |kind: HirExprKind| expr(kind, PType::Bool);
        let mut bind = |name: &str, ty: PType| {
            let role = VarRole::QuantBinder;
            alloc_var(self.prog, name.into(), ty, false, role, None, Span::DUMMY)
        };
        let forall = |binder: VarId, diff: bool, body: HirExpr| {
            bool_expr(HirExprKind::Quant {
                kind: QuantKind::Forall,
                diff,
                binders: vec![binder],
                body: Box::new(body),
            })
        };

        let sent = bind("sent", PType::Event);
        let is_event = forall(
            sent,
            true,
            bool_expr(HirExprKind::Is {
                expr: Box::new(var(sent, PType::Event)),
                target: IsTarget::Event(event),
            }),
        );

        let (sent, to) = (bind("sent", PType::Event), bind("to", PType::Machine));
        let goes_to = bool_expr(HirExprKind::Targets {
            expr: Box::new(var(sent, PType::Event)),
            target: Box::new(var(to, PType::Machine)),
        });
        let is_target = binary(BinOp::In, var(to, PType::Machine), targets.clone(), span);
        let to_targets = binary(BinOp::Implies, goes_to, is_target, span);
        let to_targets = forall(sent, true, forall(to, false, to_targets));

        let mut found = vec![is_event, to_targets];
        // A function outside of the machines does not know who runs it.
        if let Some(this) = self.owner {
            let sent = bind("sent", PType::Event);
            let from_this = bool_expr(HirExprKind::SentBy {
                expr: Box::new(var(sent, PType::Event)),
                sender: Box::new(expr(HirExprKind::This(this), PType::NamedMachine(this))),
            });
            found.push(forall(sent, true, from_this));
        }
        let payload = self.prog.events[event.0 as usize].payload.clone();
        let carried: Vec<(&str, PType, HirExpr)> = match (args, &payload) {
            ([arg], PType::NamedTuple(types)) => (types.iter().enumerate())
                .map(|(index, (field, ty))| {
                    let value = match &arg.kind {
                        HirExprKind::NamedTuple(fields) => fields[index].1.clone(),
                        _ => {
                            let (base, field) = (Box::new(arg.clone()), field.clone());
                            let kind = HirExprKind::FieldAccess { base, field, index };
                            expr(kind, ty.clone())
                        }
                    };
                    (field.as_str(), ty.clone(), value)
                })
                .collect(),
            ([arg], _) => vec![("payload", payload.clone(), arg.clone())],
            _ => Vec::new(),
        };
        for (field, field_ty, value) in carried {
            let ty = PType::EventInstance(event);
            let role = VarRole::QuantBinder;
            let sent = alloc_var(
                self.prog,
                "sent".into(),
                ty.clone(),
                false,
                role,
                None,
                Span::DUMMY,
            );
            let kind = HirExprKind::EventPayloadAccess {
                base: Box::new(var(sent, ty)),
                field: field.into(),
            };
            let same = binary(BinOp::Eq, expr(kind, field_ty), value, span);
            found.push(forall(sent, true, same));
        }
        (found.into_iter())
            .map(|body| HirLoopInvariant {
                name: None,
                body,
                span,
            })
            .collect()
    }
}

/// Whether `e` only reads and cannot fail. Then computing it for each target, or not at all, makes
/// no difference, because the loop does nothing but send.
fn is_fixed(e: &HirExpr) -> bool {
    match &e.kind {
        HirExprKind::EventRef(_)
        | HirExprKind::EnumElem(..)
        | HirExprKind::Bool(_)
        | HirExprKind::Int(_)
        | HirExprKind::Float(_)
        | HirExprKind::String(_)
        | HirExprKind::Null
        | HirExprKind::This(_)
        | HirExprKind::Default(_)
        | HirExprKind::Var(_) => true,
        HirExprKind::Tuple(es) => es.iter().all(is_fixed),
        HirExprKind::NamedTuple(fs) => fs.iter().all(|(_, e)| is_fixed(e)),
        HirExprKind::FieldAccess { base, .. } | HirExprKind::TupleAccess { base, .. } => {
            is_fixed(base)
        }
        _ => false,
    }
}
