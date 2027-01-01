//! Queries: `forall (x in s) :: e`, `exists (x in s) :: e` and `{e for x in s if c}`.

use p_ir::p_sema::QuantKind;
use p_ir::p_sema::hir::{HirExpr, HirExprKind, HirQuery, HirStmt, QueryOp, QueryOver};
use p_ir::p_sema::ty::PType;

use super::failures::implies;
use super::{HandlerExprCtx, SpecExprCtx, and, expr_has_prop_subexpr, is_plain, settled};
use crate::checks::can_fail;

/// Lean's own limit, 128, is too small for a formula with about ten queries in each other.
const LARGER_SEARCH: &str = "set_option synthInstance.maxSize 1000";

/// Lean itself decides this only for `Nat`.
const DECIDABLE_RANGE: &str = "\
instance decidableRange (lo hi : Int) (P : Int → Prop) [DecidablePred P] :
    Decidable (∀ i : Int, lo ≤ i → i < hi → P i) :=
  decidable_of_iff (∀ n : Nat, ∀ _ : n < (hi - lo).toNat, P (lo + n))
    ⟨fun h i l r => by
      have e : lo + ((i - lo).toNat : Int) = i := by omega
      exact e ▸ h (i - lo).toNat (by omega),
     fun h n r => h _ (by omega) (by omega)⟩";

/// What a query goes through, in Lean.
pub(crate) enum Source {
    Set(String),
    /// A map, and what a lookup gives for a key that is not in it.
    Map(String, String),
    Seq(String),
    Range(String, String),
}

impl Source {
    /// `over` are the terms for the parts of `q.over`.
    fn new(cx: &SpecExprCtx<'_>, q: &HirQuery, over: Vec<String>) -> Self {
        let mut over = (over.into_iter()).map(|term| match &q.over {
            QueryOver::Range(..) if !is_plain(&term) => settled(&format!("({term} : Int)")),
            _ => settled(&term),
        });
        let mut next = || over.next().unwrap_or_default();
        match &q.over {
            QueryOver::Range(..) => Source::Range(next(), next()),
            QueryOver::Collection(all) => match &all.ty {
                PType::Set(_) => Source::Set(next()),
                PType::Map(_, v) => Source::Map(next(), cx.types.default_expr(cx.core, v)),
                _ => Source::Seq(next()),
            },
        }
    }

    /// The conditions that make `x` an element.
    fn has(&self, x: &str, computed: bool) -> Vec<String> {
        match self {
            Source::Map(m, _) if computed => vec![format!("{x} ∈ {m}.keySet")],
            Source::Set(all) | Source::Seq(all) | Source::Map(all, _) => {
                vec![format!("{x} ∈ {all}")]
            }
            Source::Range(lo, hi) => vec![format!("{lo} ≤ {x}"), format!("{x} < {hi}")],
        }
    }

    /// The elements as a list. Only that of a sequence or a range has an order that means something.
    fn list(&self) -> String {
        match self {
            Source::Set(s) => format!("{s}.support"),
            Source::Map(m, _) => format!("{m}.keySet.support"),
            Source::Seq(s) => s.clone(),
            Source::Range(lo, hi) => format!(
                "((List.range ({hi} - {lo} : Int).toNat).map (fun n__ => {lo} + Int.ofNat n__))"
            ),
        }
    }

    /// The elements as a set, if they are one already.
    fn set(&self) -> Option<String> {
        match self {
            Source::Set(s) => Some(s.clone()),
            Source::Map(m, _) => Some(format!("{m}.keySet")),
            Source::Seq(_) | Source::Range(..) => None,
        }
    }
}

impl SpecExprCtx<'_> {
    pub(super) fn query(&mut self, q: &HirQuery, ty: &PType) -> String {
        let over: Vec<String> = q.over.parts().iter().map(|e| self.emit_val(e)).collect();
        let source = Source::new(self, q, over);
        self.query_over(q, &source, ty)
    }

    fn query_over(&mut self, q: &HirQuery, all: &Source, ty: &PType) -> String {
        match q.op {
            QueryOp::All => self.each(QuantKind::Forall, q, all, |cx| cx.emit_prop(&q.body)),
            // Lean can compute `∀` over a set, a map or a range, but not `∃`.
            QueryOp::Any if self.computes => {
                let none = self.each(QuantKind::Forall, q, all, |cx| {
                    format!("¬ ({})", cx.emit_prop_open(&q.body))
                });
                format!("(¬ {none})")
            }
            QueryOp::Any => self.each(QuantKind::Exists, q, all, |cx| cx.emit_prop(&q.body)),
            QueryOp::Build => self.build(q, all, ty),
        }
    }

    fn build(&mut self, q: &HirQuery, all: &Source, ty: &PType) -> String {
        let (PType::Set(result) | PType::Seq(result)) = ty else {
            return "default".into();
        };
        // Lean cannot always find the type of an element before it needs it.
        let t = self.element_type(q);
        let is_set = matches!(ty, PType::Set(_));
        let unchanged = matches!(q.body.kind, HirExprKind::Var(x) if x == q.item);
        if is_set
            && unchanged
            && let Some(set) = all.set()
        {
            return match &q.cond {
                None => set,
                Some(cond) => {
                    let test = self.with_element(q, all, |cx, x| {
                        let cond = cx.computed(|cx| cx.emit_prop_open(cond));
                        format!("(fun ({x} : {t}) => {cond})")
                    });
                    if self.needs_choice(cond) {
                        format!("(@PLean.PSet.filter _ _ {set} {test} (Classical.decPred _))")
                    } else {
                        format!("(PLean.PSet.filter {set} {test})")
                    }
                }
            };
        }
        let mut list = all.list();
        if let Some(cond) = &q.cond {
            let test = self.with_element(q, all, |cx, x| {
                let needs_choice = cx.needs_choice(cond);
                let cond = cx.computed(|cx| cx.emit_prop_open(cond));
                match needs_choice {
                    true => {
                        format!("fun ({x} : {t}) => @decide ({cond}) (Classical.propDecidable _)")
                    }
                    false => format!("fun ({x} : {t}) => decide ({cond})"),
                }
            });
            list = format!("({list}.filter ({test}))");
        }
        if !unchanged {
            let ty = self.types.format_ptype(self.core, result, false);
            let value = self.with_element(q, all, |cx, x| {
                let value = cx.emit_ref_expected(&q.body, Some(result));
                format!("fun ({x} : {t}) => ({value} : {ty})")
            });
            list = format!("({list}.map ({value}))");
        }
        if is_set {
            format!("(PLean.PSet.ofList {list})")
        } else {
            list
        }
    }

    /// Whether Lean has no way to compute if `e` holds, as for `sent e`.
    fn needs_choice(&self, e: &HirExpr) -> bool {
        expr_has_prop_subexpr(e, &self.pures.prop_pures)
    }

    /// `∀ x, x ∈ all → then` or `∃ x, x ∈ all ∧ then`, without anything around it that ends the
    /// binder. `then` is written with the variables of `q` in scope.
    fn each(
        &mut self,
        kind: QuantKind,
        q: &HirQuery,
        all: &Source,
        then: impl FnOnce(&mut Self) -> String,
    ) -> String {
        let (binder, joined) = match kind {
            QuantKind::Forall => ("∀", "→"),
            QuantKind::Exists => ("∃", "∧"),
        };
        let t = self.element_type(q);
        let computes = self.computes;
        self.with_element(q, all, |cx, x| {
            let conditions: String = (all.has(x, computes).iter())
                .map(|c| format!("{c} {joined} "))
                .collect();
            let outer = cx.given.len();
            (cx.given).extend(all.has(x, false).iter().map(|c| format!("({c})")));
            let then = then(cx);
            cx.given.truncate(outer);
            match then {
                always if always == "True" && matches!(kind, QuantKind::Forall) => always,
                then => format!("({binder} ({x} : {t}), {conditions}{then})"),
            }
        })
    }

    fn element_type(&self, q: &HirQuery) -> String {
        let ty = &self.core.vars[q.item.0 as usize].ty;
        self.types.format_ptype(self.core, ty, false)
    }

    /// Runs `write` where the variables of `q` stand for an element of `all`, whose name it gets.
    fn with_element(
        &mut self,
        q: &HirQuery,
        all: &Source,
        write: impl FnOnce(&mut Self, &str) -> String,
    ) -> String {
        let outer = (self.active_names.clone(), self.var_renames.clone());
        let x = self.alloc_binder_name(q.item);
        if let (Some(value), Source::Map(m, default)) = (q.value, all) {
            let value_of = format!("(({m}.get {x}).getD {default})");
            self.var_renames.insert(value, value_of);
        }
        let term = write(self, &x);
        (self.active_names, self.var_renames) = outer;
        term
    }

    /// The condition for evaluating a query over `all` for every element without an error, or
    /// "True".
    fn elements_do_not_fail(&mut self, q: &HirQuery, all: &Source) -> String {
        if !(q.cond.iter().chain([&q.body])).any(|e| can_fail(self.core, e)) {
            return "True".into();
        }
        self.each(QuantKind::Forall, q, all, |cx| {
            let Some(cond) = &q.cond else {
                return cx.no_failure(&q.body);
            };
            let fine = cx.no_failure(cond);
            let body = cx.given(cond, true, &fine, |cx| cx.no_failure(&q.body));
            and(fine, implies(&cx.emit_prop(cond), body))
        })
    }

    /// What `q` goes through, and the condition for evaluating that without an error, or "True".
    fn source(&mut self, q: &HirQuery) -> (Source, String) {
        let mut fine = "True".to_string();
        let mut over = Vec::new();
        for part in q.over.parts() {
            fine = and(fine, self.no_failure(part));
            over.push(self.emit_val(part));
        }
        (Source::new(self, q, over), fine)
    }

    /// The condition for evaluating `q` without an error, or "True".
    pub(super) fn query_does_not_fail(&mut self, q: &HirQuery) -> String {
        let (source, fine) = self.source(q);
        and(fine, self.elements_do_not_fail(q, &source))
    }

    /// Says that the `forall` query `q` can be evaluated without an error and is true.
    pub(super) fn query_holds(&mut self, q: &HirQuery) -> String {
        let (source, fine) = self.source(q);
        let each = self.each(QuantKind::Forall, q, &source, |cx| cx.emit_holds(&q.body));
        and(fine, each)
    }
}

impl HandlerExprCtx<'_> {
    /// A query in a handler, and an assertion in front of it if it can fail. What it goes through
    /// is computed once.
    pub(super) fn query(&mut self, q: &HirQuery, ty: &PType) -> String {
        let mut over = Vec::new();
        for part in q.over.parts() {
            let term = self.emit_val(part);
            over.push(self.bind_if_complex(part, term, "all"));
        }
        let mut cx = self.without_effects();
        let source = Source::new(&cx, q, over);
        let fine = cx.elements_do_not_fail(q, &source);
        let term = cx.query_over(q, &source, ty);
        if fine != "True" {
            self.hoisted.push(format!("assert {fine}"));
        }
        term
    }
}

/// What a file needs so that Lean can compute the queries in these statements and expressions.
pub(crate) fn queries_header<'e>(
    stmts: impl IntoIterator<Item = &'e HirStmt>,
    exprs: impl IntoIterator<Item = &'e HirExpr>,
) -> Vec<&'static str> {
    let (mut any, mut range) = (false, false);
    let mut look = |e: &'e HirExpr| {
        for q in queries(e) {
            any = true;
            range |= matches!(q.over, QueryOver::Range(..));
        }
    };
    stmts.into_iter().for_each(|s| s.each_expr(&mut look));
    exprs.into_iter().for_each(&mut look);
    let parts = [(any, LARGER_SEARCH), (range, DECIDABLE_RANGE)];
    (parts.into_iter().filter(|(needed, _)| *needed))
        .map(|(_, text)| text)
        .collect()
}

fn queries(e: &HirExpr) -> Vec<&HirQuery> {
    let mut found: Vec<&HirQuery> = (e.children().into_iter()).flat_map(queries).collect();
    if let HirExprKind::Query(q) = &e.kind {
        found.push(q);
    }
    found
}
