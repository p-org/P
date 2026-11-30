/-
EPaxos*: finishing by hand the goals whose solver proofs crush cannot replay.

Left to `#pverify`, such a goal makes its obligation trust the solver (`Crush.crushSorry`). Under
`pverify.trust "reconstruct"`, `pverify_auto` leaves it open instead, and one of the two tactics
here finishes it. Both first split the conditionals of the hypotheses (the branches of the step,
and whether an entry is the one the step wrote) and substitute.

`witness_close` is for an invariant that concludes that a message was sent
(`∃ e : ev, sent e s ∧ …`): an existential over the message's index, sender, target and
payload, where crush's reconstruction tries witnesses built from constructors, one existential
at a time. It gives the witness the solver found by instantiation:

- for an entry the step did not add, the message the invariant names before the step
  (`solve_by_elim` with the invariant, through `ex_keep` when the step sends: the log is
  extended, never changed);
- for an entry the step added, the message it received (`hlog`) or the first one it sent
  (`log_new`, `log_one`: index `g.clock`).

`split_close` is for the other goals: it takes keys apart (`cases_keys`: a key is equal to one
with the same fields) and finishes with `grind`, after naming the four cases of each phase
(`phase_cases`: `grind` does not split an enumeration).
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean

/-! ## The log after a step that sends -/

/-- A message of the log before the step is in the log after it. -/
theorem log_keep {g : GW} {get : Nat → Option (Packet E)} {size id : Nat} {m : Packet E}
    (hlogs : ∀ (j : Nat), g.clock ≤ j → g.log j = none) (h : g.log id = some m) :
    (if g.clock ≤ id ∧ id < size then get id else g.log id) = some m := by
  have hn : ¬ (g.clock ≤ id ∧ id < size) := fun ⟨hge, _⟩ => by
    rw [hlogs id hge] at h
    cases h
  rw [if_neg' hn]
  exact h

/-- The message an invariant names before the step is still there after it. -/
theorem ex_keep {α : Type} {g : GW} {get : Nat → Option (Packet E)} {size : Nat}
    (hlogs : ∀ (j : Nat), g.clock ≤ j → g.log j = none) (mk : α → E) (Q : α → Prop)
    (h : ∃ id src target b, g.log id = some { src := src, dst := target, ev := mk b } ∧ Q b) :
    ∃ id src target b, (if g.clock ≤ id ∧ id < size then get id else g.log id) =
      some { src := src, dst := target, ev := mk b } ∧ Q b := by
  obtain ⟨id, src, target, b, hl, hq⟩ := h
  exact ⟨id, src, target, b, log_keep hlogs hl, hq⟩

/-- The first message the step sends. -/
theorem log_new {get lg : Nat → Option (Packet E)} {size c : Nat} {m : Packet E}
    (hsz : c + 1 ≤ size) (hget : ∀ (j : Nat), j < c + 1 → get j = if j = c then some m else none) :
    (if c ≤ c ∧ c < size then get c else lg c) = some m := by
  rw [if_pos' ⟨Nat.le_refl c, hsz⟩, hget c (Nat.lt_succ_self c), if_pos' rfl]

/-- The message of a step that sends one. -/
theorem log_one {lg : Nat → Option (Packet E)} {c : Nat} {m : Packet E} :
    (if c ≤ c ∧ c < c + 1 then (if c = c then some m else none) else lg c) = some m := by
  rw [if_pos' ⟨Nat.le_refl c, Nat.lt_succ_self c⟩, if_pos' rfl]

/-- A command's phase is one of four (`grind` does not split an enumeration by itself). -/
theorem tPhase_cases (p : tPhase) :
    p = .Initial ∨ p = .PreAccepted ∨ p = .Accepted ∨ p = .Committed := by
  cases p <;> simp

/-! ## The tactic -/

open Lean Elab Tactic Meta

/-- Split each `if` of the proposition hypotheses, and each disjunction among them, until none
is left (`fuel` bounds the splits along a branch). -/
partial def splitHyps (g : MVarId) (fuel : Nat) : MetaM (List MVarId) := g.withContext do
  if fuel == 0 then return [g]
  for d in ← getLCtx do
    if d.isImplementationDetail then continue
    unless ← isProp d.type do continue
    if let some (g₁, g₂) ← splitIfLocalDecl? g d.fvarId then
      return (← splitHyps g₁ (fuel - 1)) ++ (← splitHyps g₂ (fuel - 1))
    if (← whnfR d.type).isAppOfArity ``Or 2 then
      let gs ← g.cases d.fvarId
      let mut out := []
      for s in gs do out := out ++ (← splitHyps s.mvarId (fuel - 1))
      return out
  return [g]

/-- `split_hyps`: `splitHyps` on the main goal. -/
elab "split_hyps" : tactic => liftMetaTactic fun g => splitHyps g 24

/-- Replace each local key `k : tKey` by `⟨cid, bal⟩`, so that an equation between keys
follows from their fields. -/
partial def casesKeys (g : MVarId) : MetaM (List MVarId) := g.withContext do
  for d in ← getLCtx do
    if d.isImplementationDetail then continue
    if (← whnfR d.type).isConstOf ``tKey then
      let mut out := []
      for s in ← g.cases d.fvarId do out := out ++ (← casesKeys s.mvarId)
      return out
  return [g]

/-- `cases_keys`: `casesKeys` on the main goal. -/
elab "cases_keys" : tactic => liftMetaTactic casesKeys

/-- The phases (`tPhase`) the goal and the hypotheses without binders name, other than the
four constants. -/
partial def phaseTerms (e : Expr) (acc : Array Expr) : MetaM (Array Expr) := do
  let mut acc := acc
  if !e.hasLooseBVars && !e.hasMVar && !e.isConst && !acc.contains e then
    if ← (try return (← whnfR (← inferType e)).isConstOf ``tPhase catch _ => return false) then
      acc := acc.push e
  match e with
  | .app f a => phaseTerms a (← phaseTerms f acc)
  | .proj _ _ b | .mdata _ b => phaseTerms b acc
  | _ => return acc

/-- `phase_cases`: for each phase `t` of `phaseTerms`, the hypothesis `t = Initial ∨ … ∨ t =
Committed`. -/
elab "phase_cases" : tactic => liftMetaTactic fun g => g.withContext do
  let mut ts ← phaseTerms (← instantiateMVars (← g.getType)) #[]
  for d in ← getLCtx do
    if d.isImplementationDetail then continue
    let ty ← instantiateMVars d.type
    if ← isProp ty then
      unless ty.isForall do ts ← phaseTerms ty ts
  let mut g := g
  for t in ts do
    g := (← g.note `hphase (← mkAppM ``tPhase_cases #[t])).2
  return [g]

/-- The conjuncts left once the witness is chosen: equations that hold by definition, a
hypothesis, or a set included in itself. -/
macro "witness_rest" : tactic => `(tactic| (
  repeat' (first | rfl | assumption | (intros; assumption) | constructor)))

/-- One round of case analysis: split the hypotheses, substitute the equations between
variables, and compute set membership and record fields. -/
macro "witness_split" : tactic => `(tactic| (
  split_hyps
  all_goals (try subst_vars)
  all_goals (try simp only [Option.some.injEq, PSet.mem_add, PSet.mem_empty, Bool.or_eq_true,
    decide_eq_true_eq, Bool.or_false, Bool.false_or, Bool.false_eq_true, or_false, false_or]
    at *)))

/-- `fresh_heartbeats tac`: `tac` with a heartbeat budget of its own, as large as the theorem's
(`maxHeartbeats`). A theorem's budget counts from its start, and `pverify_auto`, which runs
without a limit, may have used it up by the time a tactic after it runs. -/
elab "fresh_heartbeats " tac:tacticSeq : tactic => do
  let n := maxHeartbeats.get (← getOptions)
  withTheReader Core.Context (fun c => { c with maxHeartbeats := n * 1000 }) <|
    Core.withCurrHeartbeats (evalTactic tac)

/-- Close a goal `∃ id src target b, log id = some ⟨src, target, ev b⟩ ∧ …` left by
`pverify_auto` (see the head of this file). -/
macro "witness_close" : tactic => `(tactic| fresh_heartbeats (
  witness_split
  all_goals witness_split
  all_goals witness_split
  all_goals first
    | contradiction
    | (solve_by_elim (maxDepth := 8); done)
    | (refine ex_keep (by assumption) _ _ ?_; solve_by_elim (maxDepth := 8); done)
    | (refine ⟨_, _, _, _, (by assumption), ?_⟩; witness_rest; done)
    | (refine ⟨_, _, _, _, log_keep (by assumption) (by assumption), ?_⟩; witness_rest; done)
    | (refine ⟨_, _, _, _, log_new (by assumption) (by assumption), ?_⟩; witness_rest; done)
    | (refine ⟨_, _, _, _, log_one, ?_⟩; witness_rest; done)))

/-- Close a goal left by `pverify_auto` that holds in each case of the step's conditionals, with
the keys taken apart (`grind` for what is left, with the phases named split four ways). -/
macro "split_close" : tactic => `(tactic| fresh_heartbeats (
  witness_split
  all_goals witness_split
  all_goals cases_keys
  all_goals witness_split
  all_goals first
    | contradiction
    | (solve_by_elim (maxDepth := 8); done)
    | grind
    | (simp only [decide_eq_false_iff_not, decide_eq_true_eq] at *; phase_cases; grind)))

end EPaxos
