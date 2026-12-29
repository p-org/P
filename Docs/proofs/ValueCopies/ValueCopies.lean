/-!
# Copy insertion refines value semantics

An abstract model of the value-copy discipline in PChecker's C# lowering.

P has value semantics: after `x = y`, changing `x` must not change `y`. The C# backend
implements values as mutable heap objects, so the lowering must insert a copy wherever a
variable is assigned from another variable (`CopyIfNeeded` in `IRTransformer.CSharp.cs`).

This file proves, for a small imperative language with sequences:

* `copy_refines_value` — the copy-inserting, reference-based semantics agrees with the
  value semantics on every variable, for every well-formed program.
* `alias_unsound` — without the copy, the two semantics disagree (a concrete counterexample),
  so the copy is necessary.
* `fresh_rhs_needs_no_copy` — a right-hand side that is not a variable needs no copy, which
  is the reason `IsFresh` may treat it as fresh.

What this does NOT model: the C# code itself, the scheduler, foreign code, `PSet`/`PMap`
hashing, and the generated-code async structure. It models the copy discipline only.
-/

namespace CopyModel

/-! ## Syntax and value semantics -/

/-- P values: integers and sequences. A sequence's elements are values, not references. -/
inductive V where
  | int : Int → V
  | seq : List V → V

instance : Inhabited V := ⟨.int 0⟩

/-- Expressions read whole variables (`var`) or one element (`get`). Variables are natural numbers. -/
inductive Expr where
  | lit : Int → Expr
  | var : Nat → Expr
  | get : Nat → Nat → Expr

/-- Statements: assignment to a variable, in-place element update, and sequencing. -/
inductive Stmt where
  | skip : Stmt
  | assign : Nat → Expr → Stmt
  | setElem : Nat → Nat → Expr → Stmt
  | seq : Stmt → Stmt → Stmt

/-- Evaluates an expression, looking variables up with `look`. Evaluation creates no references. -/
def evalGen (look : Nat → V) : Expr → V
  | .lit n => .int n
  | .var x => look x
  | .get x i =>
    match look x with
    | .seq xs => xs.getD i (.int 0)
    | .int _ => .int 0

/-- Replaces element `i` of a sequence; other values are unchanged. -/
def setElemV : V → Nat → V → V
  | .seq xs, i, w => .seq (xs.set i w)
  | .int n, _, _ => .int n

/-- Value semantics: the environment maps each variable to its value. -/
def execV (env : Nat → V) : Stmt → (Nat → V)
  | .skip => env
  | .assign x e => fun y => if y = x then evalGen env e else env y
  | .setElem x i e => fun y => if y = x then setElemV (env x) i (evalGen env e) else env y
  | .seq s t => execV (execV env s) t

/-! ## Reference semantics

The heap maps cell indices to values; `next` is the next free index. The environment maps
each variable to the cell holding its value. Without copies two variables may share a cell. -/

structure Heap where
  next : Nat
  cells : Nat → V

structure RState where
  heap : Heap
  ref : Nat → Nat

/-- Allocates a fresh cell holding `v`. Returns the new heap and the cell index. -/
def Heap.alloc (h : Heap) (v : V) : Heap × Nat :=
  ({ next := h.next + 1, cells := fun j => if j = h.next then v else h.cells j }, h.next)

/-- Overwrites cell `i`. -/
def Heap.write (h : Heap) (i : Nat) (v : V) : Heap :=
  { h with cells := fun j => if j = i then v else h.cells j }

/-- Reference semantics. With `copy := true` an assignment from a variable allocates a new cell
    (copy insertion); with `copy := false` the two variables share one cell. -/
def execR (copy : Bool) (s : RState) : Stmt → RState
  | .skip => s
  | .assign x (.var y) =>
    if copy then
      let r := s.heap.alloc (s.heap.cells (s.ref y))
      { heap := r.1, ref := fun z => if z = x then r.2 else s.ref z }
    else
      { s with ref := fun z => if z = x then s.ref y else s.ref z }
  | .assign x e =>
    let r := s.heap.alloc (evalGen (fun z => s.heap.cells (s.ref z)) e)
    { heap := r.1, ref := fun z => if z = x then r.2 else s.ref z }
  | .setElem x i e =>
    let w := setElemV (s.heap.cells (s.ref x)) i (evalGen (fun z => s.heap.cells (s.ref z)) e)
    { s with heap := s.heap.write (s.ref x) w }
  | .seq t u => execR copy (execR copy s t) u

/-! ## Well-formedness and the invariant -/

/-- Every variable an expression reads is below `N`. -/
def ExprWF (N : Nat) : Expr → Prop
  | .lit _ => True
  | .var x => x < N
  | .get x _ => x < N

/-- Every variable a statement mentions is below `N`. -/
def StmtWF (N : Nat) : Stmt → Prop
  | .skip => True
  | .assign x e => x < N ∧ ExprWF N e
  | .setElem x _ e => x < N ∧ ExprWF N e
  | .seq s t => StmtWF N s ∧ StmtWF N t

/-- Two lookups that agree on the variables below `N` give the same value for a well-formed
    expression. -/
theorem evalGen_congr {N : Nat} {l₁ l₂ : Nat → V} (h : ∀ x < N, l₁ x = l₂ x) :
    ∀ e : Expr, ExprWF N e → evalGen l₁ e = evalGen l₂ e
  | .lit _, _ => rfl
  | .var x, hx => h x hx
  | .get x i, hx => by simp only [evalGen, h x hx]

/-- The invariant relating a value environment to a reference state, for variables below `N`:

1. each variable's cell holds its value;
2. each variable's cell is allocated;
3. no two distinct variables share a cell. -/
def Inv (N : Nat) (env : Nat → V) (s : RState) : Prop :=
  (∀ x < N, s.heap.cells (s.ref x) = env x) ∧
  (∀ x < N, s.ref x < s.heap.next) ∧
  (∀ x < N, ∀ y < N, s.ref x = s.ref y → x = y)

/-- Assigning a freshly allocated cell to `x` keeps the invariant. -/
theorem inv_alloc {N x : Nat} {env env' : Nat → V} {s : RState} (hI : Inv N env s)
    (hx : x < N) (v : V) (hv : env' x = v) (hother : ∀ z, z ≠ x → env' z = env z) :
    Inv N env' { heap := (s.heap.alloc v).1,
                 ref := fun z => if z = x then (s.heap.alloc v).2 else s.ref z } := by
  obtain ⟨h1, h2, h3⟩ := hI
  refine ⟨?_, ?_, ?_⟩
  · intro z hz
    by_cases hzx : z = x
    · subst hzx
      simp [Heap.alloc, hv]
    · have hne : s.ref z ≠ s.heap.next := Nat.ne_of_lt (h2 z hz)
      simp [Heap.alloc, hzx, hne]
      rw [hother z hzx]
      exact h1 z hz
  · intro z hz
    by_cases hzx : z = x
    · simp [Heap.alloc, hzx]
    · simp only [Heap.alloc, hzx, if_false]
      exact Nat.lt_succ_of_lt (h2 z hz)
  · intro z hz w hw hzw
    by_cases hzx : z = x <;> by_cases hwx : w = x
    · exact hzx.trans hwx.symm
    · simp only [Heap.alloc, hzx, hwx, if_true, if_false] at hzw
      exact absurd hzw (Nat.ne_of_gt (h2 w hw))
    · simp only [Heap.alloc, hzx, hwx, if_true, if_false] at hzw
      exact absurd hzw.symm (Nat.ne_of_gt (h2 z hz))
    · simp only [hzx, hwx, if_false] at hzw
      exact h3 z hz w hw hzw

/-- Overwriting the cell of `x` keeps the invariant. -/
theorem inv_write {N x : Nat} {env env' : Nat → V} {s : RState} (hI : Inv N env s)
    (hx : x < N) (u : V) (hu : env' x = u) (hother : ∀ z, z ≠ x → env' z = env z) :
    Inv N env' { s with heap := s.heap.write (s.ref x) u } := by
  obtain ⟨h1, h2, h3⟩ := hI
  refine ⟨?_, ?_, ?_⟩
  · intro z hz'
    by_cases hzx : z = x
    · subst hzx
      simp [Heap.write, hu]
    · have hne : s.ref z ≠ s.ref x := fun heq => hzx (h3 z hz' x hx heq)
      simp [Heap.write, hne]
      rw [hother z hzx]
      exact h1 z hz'
  · intro z hz'
    exact h2 z hz'
  · intro z hz' w hw hzw
    exact h3 z hz' w hw hzw

/-! ## Simulation -/

/-- With copy insertion, an assignment allocates a cell holding the value of its right-hand side,
    read through the current cells. This is what `execR true` does for every right-hand side. -/
theorem execR_assign_copy (st : RState) (x : Nat) (e : Expr) :
    execR true st (.assign x e) =
      let r := st.heap.alloc (evalGen (fun z => st.heap.cells (st.ref z)) e)
      { heap := r.1, ref := fun z => if z = x then r.2 else st.ref z } := by
  cases e <;> simp [execR, evalGen]

/-- Main simulation: for a well-formed statement, copy insertion preserves the invariant. -/
theorem inv_exec (N : Nat) : ∀ (s : Stmt) (env : Nat → V) (st : RState),
    StmtWF N s → Inv N env st → Inv N (execV env s) (execR true st s) := by
  intro s
  induction s with
  | skip =>
    intro env st _ hI
    exact hI
  | assign x e =>
    intro env st hwf hI
    obtain ⟨hx, he⟩ := hwf
    have hcongr : evalGen env e = evalGen (fun z => st.heap.cells (st.ref z)) e :=
      evalGen_congr (fun z hz => (hI.1 z hz).symm) e he
    rw [execR_assign_copy]
    apply inv_alloc hI hx
    · simp [execV, hcongr]
    · intro z hzx
      simp [execV, hzx]
  | setElem x i e =>
    intro env st hwf hI
    obtain ⟨hx, he⟩ := hwf
    have hcongr : evalGen env e = evalGen (fun z => st.heap.cells (st.ref z)) e :=
      evalGen_congr (fun z hz => (hI.1 z hz).symm) e he
    have hxcell : env x = st.heap.cells (st.ref x) := (hI.1 x hx).symm
    show Inv N (execV env (.setElem x i e))
      { st with heap := st.heap.write (st.ref x) (setElemV (st.heap.cells (st.ref x)) i (evalGen (fun z => st.heap.cells (st.ref z)) e)) }
    apply inv_write hI hx
    · simp [execV, hxcell, hcongr]
    · intro z hzx
      simp [execV, hzx]
  | seq t u iht ihu =>
    intro env st hwf hI
    exact ihu _ _ hwf.2 (iht env st hwf.1 hI)

/-- The initial reference state: variable `x` owns cell `x`, which holds its initial value. -/
def initState (N : Nat) (init : Nat → V) : RState :=
  { heap := { next := N, cells := init }, ref := id }

theorem init_inv (N : Nat) (init : Nat → V) : Inv N init (initState N init) := by
  refine ⟨?_, ?_, ?_⟩
  · intro x _
    simp [initState]
  · intro x hx
    simp [initState, hx]
  · intro x _ y _ hxy
    simpa [initState] using hxy

/-- **Copy insertion refines value semantics.** For every well-formed program, after running the
    copy-inserting reference semantics, every variable's cell holds the value that value
    semantics gives it. -/
theorem copy_refines_value (N : Nat) (init : Nat → V) (s : Stmt) (hwf : StmtWF N s) :
    ∀ x < N, ((execR true (initState N init) s).heap.cells ((execR true (initState N init) s).ref x)
      = execV init s x) :=
  fun x hx => (inv_exec N s init (initState N init) hwf (init_inv N init)).1 x hx

/-! ## Why the copy is needed -/

/-- Without copy insertion, `x = y` makes the two variables share one cell. -/
theorem assign_var_alias (st : RState) (x y : Nat) :
    execR false st (.assign x (.var y)) = { st with ref := fun z => if z = x then st.ref y else st.ref z } := by
  simp [execR]

/-- A concrete program where the missing copy is observable. Variable 0 holds `[1]`, variable 1
    holds `[0]`. The program runs `x1 = x0; x1[0] = 5`. In value semantics only `x1` changes. -/
def aliasProgram : Stmt :=
  .seq (.assign 1 (.var 0)) (.setElem 1 0 (.lit 5))

def aliasInit : Nat → V
  | 0 => .seq [.int 1]
  | _ => .seq [.int 0]

/-- Copy insertion gives the value semantics result for variable 0. -/
theorem alias_copy_correct :
    (execR true (initState 2 aliasInit) aliasProgram).heap.cells
        ((execR true (initState 2 aliasInit) aliasProgram).ref 0) = .seq [.int 1] := by
  simp [aliasProgram, execR, initState, Heap.alloc, Heap.write, setElemV, evalGen, aliasInit]

/-- Without copy insertion, writing `x1[0]` changes `x0` too: the reference semantics disagrees
    with value semantics on variable 0. -/
theorem alias_unsound :
    (execR false (initState 2 aliasInit) aliasProgram).heap.cells
        ((execR false (initState 2 aliasInit) aliasProgram).ref 0) = .seq [.int 5] ∧
    execV aliasInit aliasProgram 0 = .seq [.int 1] := by
  constructor
  · simp [aliasProgram, execR, initState, Heap.write, setElemV, evalGen, aliasInit]
  · simp [aliasProgram, execV, aliasInit]

/-! ## When no copy is needed -/

/-- A right-hand side that is not a variable is never aliased, so the copy flag does not change
    the result. This is why the C# lowering treats them as fresh and copies only the others. -/
theorem fresh_rhs_needs_no_copy (st : RState) (x : Nat) (e : Expr) (hnv : ∀ y, e ≠ .var y) :
    execR false st (.assign x e) = execR true st (.assign x e) := by
  cases e with
  | lit n => rfl
  | var y => exact absurd rfl (hnv y)
  | get y i => rfl

end CopyModel
