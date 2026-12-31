/-
Stage 2. The concrete semantics of machines (FORMAL_SEMANTICS.md, A1 to A5).

Expressions are shallow (functions of the machine's own store); statements are syntax.
Comments give the name of the rule in the document.
-/
import PSem.Reduction
open Classical
namespace P

abbrev Addr := List Nat          -- `k :: a` is the document's `a·k`; `[]` is ε
abbrev Event := Nat
abbrev Kind := Nat
abbrev Var := Nat
abbrev State := Nat
abbrev SpecId := Nat
def haltEv : Event := 0

/-- Values. `pair` stands for all composite values. -/
inductive Val
  | unit
  | num (n : Int)
  | ref (a : Addr) (perm : Event → Bool)
  | pair (x y : Val)

/-- `v.has x`: the address `x` is in `refs(v)` -/
def Val.has : Val → Addr → Prop
  | .unit, _ => False
  | .num _, _ => False
  | .ref a _, x => x = a
  | .pair v w, x => v.has x ∨ w.has x

abbrev Store := Var → Val
def Store.has (σ : Store) (x : Addr) : Prop := ∃ y, (σ y).has x
noncomputable def Store.upd (σ : Store) (x : Var) (v : Val) : Store := fun y => if y = x then v else σ y

/-- An expression: `none` is `err`.  It may use `this` and cannot make up references. -/
structure Expr where
  ev : Addr → Store → Option Val
  loc : ∀ a σ v, ev a σ = some v → ∀ x, v.has x → x = a ∨ σ.has x
/-- the argument of `choose` -/
structure Choices where
  ev : Addr → Store → Option (List Val)
  loc : ∀ a σ vs, ev a σ = some vs → ∀ v ∈ vs, ∀ x, v.has x → x = a ∨ σ.has x
abbrev Cond := Addr → Store → Option Bool

abbrev SState := State × Store
abbrev Sigma := SpecId → SState
/-- a condition that also reads the specs -/
abbrev SCond := Addr → Store → Sigma → Option Bool

def Expr.unit : Expr := ⟨fun _ _ => some .unit, by intro a σ v h x hx; cases h; exact hx.elim⟩

inductive Stmt
  | assign (x : Var) (e : Expr)
  | choose (x : Var) (e : Choices)
  | assert (c : Cond)
  | assume (c : Cond)
  | assertS (c : SCond)
  | assumeS (c : SCond)
  | ite (c : Cond) (s1 s2 : List Stmt)
  | while (c : Cond) (s : List Stmt)
  | send (t : Expr) (ev : Event) (e : Expr)
  | announce (ev : Event) (e : Expr)
  | new (x : Var) (k : Kind) (e : Expr)
  | goto (q : State) (e : Expr)
  | raise (ev : Event) (e : Expr)
  | halt
  | receive (cases : Event → Option (Var × List Stmt)) (idle : Option (List Stmt))
  -- used only at run time
  | fin                              -- the end of entry code
  | enterNow (q : State) (e : Expr)  -- the rest of `goto` after the exit code
  | haltNow                          -- the rest of `halt` after the exit code

/-- the statement contains no `case idle` -/
inductive NoIdle : Stmt → Prop
  | assign x e : NoIdle (.assign x e)
  | choose x e : NoIdle (.choose x e)
  | assert c : NoIdle (.assert c)
  | assume c : NoIdle (.assume c)
  | assertS c : NoIdle (.assertS c)
  | assumeS c : NoIdle (.assumeS c)
  | ite c {s1 s2} : (∀ s ∈ s1, NoIdle s) → (∀ s ∈ s2, NoIdle s) → NoIdle (.ite c s1 s2)
  | while c {s1} : (∀ s ∈ s1, NoIdle s) → NoIdle (.while c s1)
  | send t ev e : NoIdle (.send t ev e)
  | announce ev e : NoIdle (.announce ev e)
  | new x k e : NoIdle (.new x k e)
  | goto q e : NoIdle (.goto q e)
  | raise ev e : NoIdle (.raise ev e)
  | halt : NoIdle .halt
  | receive {cs} : (∀ ev x b, cs ev = some (x, b) → ∀ s ∈ b, NoIdle s) → NoIdle (.receive cs none)
  | fin : NoIdle .fin
  | enterNow q e : NoIdle (.enterNow q e)
  | haltNow : NoIdle .haltNow

def NoIdles (κ : List Stmt) : Prop := ∀ s ∈ κ, NoIdle s

inductive Buf | bag | perSender | queue
deriving DecidableEq

/-- a machine kind (A2) -/
structure KindDef where
  q0 : State
  σ0 : Store
  σ0_refs : ∀ x, ¬ σ0.has x
  isField : Var → Bool
  durable : Var → Bool
  durable_field : ∀ x, durable x = true → isField x = true
  buf : Buf
  recv : Event → Bool
  snd : Event → Bool
  creates : Kind → Bool
  entry : State → Option (Var × List Stmt)
  /-- after a `goto`, the entry code of this state is a segment of its own: `own(q)` in the document -/
  own : State → Bool
  exit : State → List Stmt
  on : State → Event → Option (Var × List Stmt)
  defer : State → Event → Bool
  ignore : State → Event → Bool
  idle : State → Option (List Stmt)
  restart : Option (List Stmt)
  act : State → List (Cond × Bool × List Stmt)
  /-- has `on idle` or `case idle` anywhere -/
  canIdle : Bool
  canIdle_ok : canIdle = false →
    (∀ q, idle q = none) ∧ (∀ q x s, entry q = some (x, s) → NoIdles s) ∧ (∀ q, NoIdles (exit q)) ∧
    (∀ q ev x s, on q ev = some (x, s) → NoIdles s) ∧ (∀ s, restart = some s → NoIdles s) ∧
    (∀ q g f s, (g, f, s) ∈ act q → NoIdles s)

/-- a spec: its code is a function, `none` is ↯ -/
structure SpecDef where
  obs : Event → Bool
  scope : Kind → Bool
  step : SState → Event → Val → Option SState

structure Prog where
  kind : Kind → KindDef
  spec : SpecId → SpecDef
  fits : Event → Val → Bool
  /-- `before` uses the event, or it has a label in a refinement test (C1) -/
  extraVis : Event → Bool
  /-- creations of this kind have a label in a refinement test (C1) -/
  newVis : Kind → Bool

/-- `fresh`: d = false.  `idle`: d = false and the segment started with Idle.  `done`: d = true. -/
inductive Mode | fresh | idle | done
deriving DecidableEq

structure Msg where
  src : Addr
  ev : Event
  val : Val

inductive Status
  | enter (v : Val)
  | ready
  | run (κ : List Stmt) (d : Mode)
  | put (m : Msg) (t : Addr) (κ : List Stmt)
  | wait (cases : Event → Option (Var × List Stmt)) (idle : Option (List Stmt)) (κ : List Stmt)
  | crashed
  | halted

/-- one machine; `rcv` is history: the messages it took -/
structure Rec where
  kind : Kind
  q : State
  σ : Store
  st : Status
  b : List Msg
  n : Nat
  i : Option Val
  rcv : List Msg

/-- an entry of `H`.  Kinds are recorded so that visibility is a property of the entry;
creations are recorded too. -/
inductive Entry
  | msg (a : Addr) (ka : Kind) (t : Option (Addr × Kind)) (ev : Event) (v : Val)
  | new (a : Addr) (child : Addr) (k : Kind) (v : Val)
def Entry.src : Entry → Addr
  | .msg a .. => a
  | .new a .. => a

inductive Fault | crash (k : Kind) | lose (ev : Event) | dup (ev : Event)
deriving DecidableEq

structure Cfg where
  M : Addr → Option Rec
  S : Sigma
  H : List Entry
  φ : Fault → Nat

def Cfg.kd (c : Cfg) (a : Addr) : Option Kind := (c.M a).map Rec.kind

section
variable (P : Prog)

def split (k : Kind) : Prop := (P.kind k).buf = .queue ∨ (P.kind k).canIdle = true

/-- some spec sees the event `ev` from a machine of kind `k` -/
def Observed (k : Kind) (ev : Event) : Prop := ∃ s, (P.spec s).obs ev = true ∧ (P.spec s).scope k = true
def SpecFail (S : Sigma) (k : Kind) (ev : Event) (v : Val) : Prop :=
  ∃ s, (P.spec s).obs ev = true ∧ (P.spec s).scope k = true ∧ (P.spec s).step (S s) ev v = none
/-- the specs after a send or announcement that does not fail (A4) -/
noncomputable def specRun (k : Kind) (ev : Event) (v : Val) (S : Sigma) : Sigma := fun s =>
  if (P.spec s).obs ev = true ∧ (P.spec s).scope k = true then
    ((P.spec s).step (S s) ev v).getD (S s) else S s

/-- what a step does besides changing the machine's own record -/
structure Eff where
  del : Option (Msg × Addr) := none
  hist : List Entry := []
  sp : Sigma → Sigma := id
  new : Option (Addr × Rec) := none
  flt : Option Fault := none

/-- `deliver`: nothing if the target is halted -/
noncomputable def push (m : Msg) (r : Rec) : Rec :=
  match r.st with
  | .halted => r
  | _ => { r with b := r.b ++ [m] }
noncomputable def pushO (d : Option (Msg × Addr)) (z : Addr) (r : Rec) : Rec :=
  match d with
  | some (m, t) => if z = t then push m r else r
  | none => r
def dec (f : Option Fault) (φ : Fault → Nat) : Fault → Nat := fun g => if f = some g then φ g - 1 else φ g

noncomputable def newAt (e : Option (Addr × Rec)) (z : Addr) (o : Option Rec) : Option Rec :=
  match e with
  | some (n, r) => if z = n then some r else o
  | none => o

/-- the configuration after machine `a` moved to record `r` with effect `e` -/
noncomputable def Cfg.app (c : Cfg) (a : Addr) (r : Rec) (e : Eff) : Cfg where
  M := fun z => (if z = a then some r else newAt e.new z (c.M z)).map (pushO e.del z)
  S := e.sp c.S
  H := c.H ++ e.hist
  φ := dec e.flt c.φ

/-- "locals reset" -/
def Rec.reset (r : Rec) : Store := fun x => if (P.kind r.kind).isField x then r.σ x else (P.kind r.kind).σ0 x

/-- a new machine (rule New) -/
def mkNew (k : Kind) (v : Val) : Rec :=
  match (P.kind k).entry (P.kind k).q0 with
  | some _ => ⟨k, (P.kind k).q0, (P.kind k).σ0, .enter v, [], 0, some v, []⟩
  | none => ⟨k, (P.kind k).q0, (P.kind k).σ0, .ready, [], 0, none, []⟩

/-- the messages the machine could take now: `acc(a)` -/
def Acc (r : Rec) (m : Msg) : Prop :=
  match r.st with
  | .ready => (P.kind r.kind).defer r.q m.ev = false
  | .wait cs _ _ => (cs m.ev).isSome ∨ m.ev = haltEv
  | _ => False

/-- `m` is at a position in `can(a)` of `b`, and `b'` is `b` without it -/
def CanTake (β : Buf) (acc : Msg → Prop) (b : List Msg) (m : Msg) (b' : List Msg) : Prop :=
  ∃ l r, b = l ++ m :: r ∧ b' = l ++ r ∧ acc m ∧
    match β with
    | .bag => True
    | .perSender => ∀ x ∈ l, x.src = m.src → ¬ acc x
    | .queue => ∀ x ∈ l, ¬ acc x

inductive GoK | take (m : Msg) | idle | free

/-- Starting a segment, without the change to the buffer. -/
inductive Go (a : Addr) (r : Rec) : GoK → Rec → Prop
  /- Entry -/
  | entry {v x s} : r.st = .enter v → (P.kind r.kind).entry r.q = some (x, s) →
      Go a r .free { r with st := .run (s ++ [.fin]) .fresh, σ := r.σ.upd x v }
  /- Take -/
  | takeOn {m x s} : r.st = .ready → (P.kind r.kind).on r.q m.ev = some (x, s) →
      Go a r (.take m) { r with st := .run s .fresh, σ := r.σ.upd x m.val }
  | takeIgnore {m} : r.st = .ready → (P.kind r.kind).on r.q m.ev = none →
      (P.kind r.kind).ignore r.q m.ev = true → Go a r (.take m) r
  | takeHalt {m} : r.st = .ready → (P.kind r.kind).on r.q m.ev = none →
      (P.kind r.kind).ignore r.q m.ev = false → m.ev = haltEv →
      Go a r (.take m) { r with st := .run [.halt] .fresh }
  /- Resume -/
  | resume {m cs id κ x s} : r.st = .wait cs id κ → cs m.ev = some (x, s) →
      Go a r (.take m) { r with st := .run (s ++ κ) .fresh, σ := r.σ.upd x m.val }
  | resumeHalt {m cs id κ} : r.st = .wait cs id κ → cs m.ev = none → m.ev = haltEv →
      Go a r (.take m) { r with st := .run [.raise haltEv .unit] .fresh }
  /- Idle -/
  | idleReady {s} : r.st = .ready → (P.kind r.kind).idle r.q = some s →
      Go a r .idle { r with st := .run s .idle }
  | idleWait {cs s κ} : r.st = .wait cs (some s) κ →
      Go a r .idle { r with st := .run (s ++ κ) .idle }
  /- Act -/
  | act {g f s} : r.st = .ready → (g, f, s) ∈ (P.kind r.kind).act r.q → g a r.σ = some true →
      Go a r .free { r with st := .run s .fresh }
  /- Restart -/
  | restartEntry {s v} : r.st = .crashed → (P.kind r.kind).restart = some s → r.i = some v →
      Go a r .free { r with st := .enter v }
  | restart {s} : r.st = .crashed → (P.kind r.kind).restart = some s → r.i = none →
      Go a r .free { r with st := .run s .fresh }

/-- Local steps. -/
inductive Loc (a : Addr) (r : Rec) : Rec → Prop
  | assign {x e κ d v} : r.st = .run (.assign x e :: κ) d → e.ev a r.σ = some v →
      Loc a r { r with st := .run κ d, σ := r.σ.upd x v }
  | choose {x e κ d vs v} : r.st = .run (.choose x e :: κ) d → e.ev a r.σ = some vs → v ∈ vs →
      Loc a r { r with st := .run κ d, σ := r.σ.upd x v }
  | assert {c κ d} : r.st = .run (.assert c :: κ) d → c a r.σ = some true →
      Loc a r { r with st := .run κ d }
  | assume {c κ d} : r.st = .run (.assume c :: κ) d → c a r.σ = some true →
      Loc a r { r with st := .run κ d }
  | ite {c s1 s2 κ d b} : r.st = .run (.ite c s1 s2 :: κ) d → c a r.σ = some b →
      Loc a r { r with st := .run ((if b then s1 else s2) ++ κ) d }
  | whileT {c s κ d} : r.st = .run (.while c s :: κ) d → c a r.σ = some true →
      Loc a r { r with st := .run (s ++ .while c s :: κ) d }
  | whileF {c s κ d} : r.st = .run (.while c s :: κ) d → c a r.σ = some false →
      Loc a r { r with st := .run κ d }
  | receive {cs id κ d} : r.st = .run (.receive cs id :: κ) d →
      Loc a r { r with st := .wait cs id κ }
  | goto {q e κ d} : r.st = .run (.goto q e :: κ) d →
      Loc a r { r with st := .run ((P.kind r.kind).exit r.q ++ [.enterNow q e]) d, i := none }
  /- the entry code runs in the same segment -/
  | enterIn {q e κ d v x s} : r.st = .run (.enterNow q e :: κ) d → e.ev a r.σ = some v →
      (P.kind r.kind).entry q = some (x, s) → (P.kind r.kind).own q = false →
      Loc a r { r with q := q, σ := (r.reset P).upd x v, st := .run (s ++ [.fin]) d }
  /- it is a segment of its own, or there is none -/
  | enterNow {q e κ d v} : r.st = .run (.enterNow q e :: κ) d → e.ev a r.σ = some v →
      ((P.kind r.kind).entry q = none ∨ (P.kind r.kind).own q = true) →
      Loc a r { r with q := q, σ := r.reset P, st := if ((P.kind r.kind).entry q).isSome then .enter v else .ready }
  | raiseOn {ev e κ d v x s} : r.st = .run (.raise ev e :: κ) d → e.ev a r.σ = some v →
      (P.kind r.kind).on r.q ev = some (x, s) →
      Loc a r { r with st := .run s d, σ := r.σ.upd x v, i := none }
  | raiseIgnore {ev e κ d v} : r.st = .run (.raise ev e :: κ) d → e.ev a r.σ = some v →
      (P.kind r.kind).on r.q ev = none → (P.kind r.kind).ignore r.q ev = true →
      Loc a r { r with st := .run [] d, i := none }
  | raiseHalt {ev e κ d v} : r.st = .run (.raise ev e :: κ) d → e.ev a r.σ = some v →
      (P.kind r.kind).on r.q ev = none → (P.kind r.kind).ignore r.q ev = false →
      (P.kind r.kind).defer r.q ev = false → ev = haltEv →
      Loc a r { r with st := .run [.halt] d, i := none }
  | halt {κ d} : r.st = .run (.halt :: κ) d →
      Loc a r { r with st := .run ((P.kind r.kind).exit r.q ++ [.haltNow]) d }
  | haltNow {κ d} : r.st = .run (.haltNow :: κ) d →
      Loc a r { r with st := .halted, b := [] }
  | fin {κ d} : r.st = .run (.fin :: κ) d → Loc a r { r with st := .run κ d, i := none }
  | endSeg {d} : r.st = .run [] d → Loc a r { r with st := .ready, σ := r.reset P }

/-- the message a crash still delivers -/
def Status.pending : Status → Option (Msg × Addr)
  | .put m t _ => some (m, t)
  | _ => none

/-- The steps of a machine that do not look at its buffer.
`kd` gives the kinds of the machines that exist, `S` the specs. -/
inductive Act (kd : Addr → Option Kind) (S : Sigma) (a : Addr) (r : Rec) : Eff → Rec → Prop
  | loc {r'} : Loc P a r r' → Act kd S a r {} r'
  /- assertions and `assume` that read the specs count as visible operations -/
  | assertS {c κ d} : r.st = .run (.assertS c :: κ) d → c a r.σ S = some true →
      Act kd S a r {} { r with st := .run κ .done }
  | assumeS {c κ d} : r.st = .run (.assumeS c :: κ) d → c a r.σ S = some true →
      Act kd S a r {} { r with st := .run κ .done }
  /- Send, delivered at once -/
  | send {et ev e κ d t p v k} : r.st = .run (.send et ev e :: κ) d →
      et.ev a r.σ = some (.ref t p) → e.ev a r.σ = some v → kd t = some k →
      (P.kind r.kind).snd ev = true → p ev = true → (P.kind k).recv ev = true → P.fits ev v = true →
      ¬ SpecFail P S r.kind ev v → ¬ split P k →
      Act kd S a r { del := some (⟨a, ev, v⟩, t), hist := [.msg a r.kind (some (t, k)) ev v],
                     sp := specRun P r.kind ev v } { r with st := .run κ .done }
  /- Send to a target with `split` -/
  | sendSplit {et ev e κ d t p v k} : r.st = .run (.send et ev e :: κ) d →
      et.ev a r.σ = some (.ref t p) → e.ev a r.σ = some v → kd t = some k →
      (P.kind r.kind).snd ev = true → p ev = true → (P.kind k).recv ev = true → P.fits ev v = true →
      ¬ SpecFail P S r.kind ev v → split P k →
      Act kd S a r { hist := [.msg a r.kind (some (t, k)) ev v],
                     sp := specRun P r.kind ev v } { r with st := .put ⟨a, ev, v⟩ t κ }
  | put {m t κ} : r.st = .put m t κ →
      Act kd S a r { del := some (m, t) } { r with st := .run κ .done }
  | announce {ev e κ d v} : r.st = .run (.announce ev e :: κ) d → e.ev a r.σ = some v →
      (P.kind r.kind).snd ev = true → P.fits ev v = true → ¬ SpecFail P S r.kind ev v →
      Act kd S a r { hist := [.msg a r.kind none ev v], sp := specRun P r.kind ev v }
        { r with st := .run κ .done }
  | new {x k e κ d v} : r.st = .run (.new x k e :: κ) d → e.ev a r.σ = some v →
      (P.kind r.kind).creates k = true →
      Act kd S a r { hist := [.new a (r.n :: a) k v], new := some (r.n :: a, mkNew P k v) }
        { r with st := .run κ .done, n := r.n + 1, σ := r.σ.upd x (.ref (r.n :: a) (P.kind k).recv) }
  | crash : r.st ≠ .crashed → r.st ≠ .halted →
      Act kd S a r { del := r.st.pending, flt := some (.crash r.kind) }
        { r with st := .crashed, q := (P.kind r.kind).q0,
                 σ := fun x => if (P.kind r.kind).durable x then r.σ x else (P.kind r.kind).σ0 x }

/-- the steps of machine `a` -/
inductive MStep (kd : Addr → Option Kind) (S : Sigma) (a : Addr) (r : Rec) : Eff → Rec → Prop
  | take {m r' b'} : Go P a r (.take m) r' → CanTake (P.kind r.kind).buf (Acc P r) r.b m b' →
      MStep kd S a r {} { r' with b := b', rcv := r.rcv ++ [m] }
  | idle {r'} : Go P a r .idle r' → (∀ m ∈ r.b, ¬ Acc P r m) → MStep kd S a r {} r'
  | free {r'} : Go P a r .free r' → MStep kd S a r {} r'
  | act {e r'} : Act P kd S a r e r' → MStep kd S a r e r'

/-- Lose and Dup on one buffer -/
inductive NetB : Fault → List Msg → List Msg → Prop
  | lose {l m r} : NetB (.lose m.ev) (l ++ m :: r) (l ++ r)
  | dup {l m r1 r2} : NetB (.dup m.ev) (l ++ m :: (r1 ++ r2)) (l ++ m :: (r1 ++ m :: r2))

/-- `Γ → Γ'`.  The thread `some a` is machine `a`; the thread `none` is the network. -/
inductive Step : Option Addr → Cfg → Cfg → Prop
  | mach {c a r e r'} : c.M a = some r → MStep P c.kd c.S a r e r' →
      (∀ f, e.flt = some f → 0 < c.φ f) → Step (some a) c (c.app a r' e)
  | net {c t r f b'} : c.M t = some r → NetB f r.b b' → 0 < c.φ f →
      Step none c (c.app t { r with b := b' } { flt := some f })

/-- machine `a` can step to ↯, from code -/
inductive CodeErr (kd : Addr → Option Kind) (S : Sigma) (a : Addr) (r : Rec) : Prop
  | assign {x e κ d} : r.st = .run (.assign x e :: κ) d → e.ev a r.σ = none → CodeErr kd S a r
  | choose {x e κ d} : r.st = .run (.choose x e :: κ) d → (e.ev a r.σ = none ∨ e.ev a r.σ = some []) →
      CodeErr kd S a r
  | assert {c κ d} : r.st = .run (.assert c :: κ) d → c a r.σ ≠ some true → CodeErr kd S a r
  | assume {c κ d} : r.st = .run (.assume c :: κ) d → c a r.σ = none → CodeErr kd S a r
  | assertS {c κ d} : r.st = .run (.assertS c :: κ) d → c a r.σ S ≠ some true → CodeErr kd S a r
  | assumeS {c κ d} : r.st = .run (.assumeS c :: κ) d → c a r.σ S = none → CodeErr kd S a r
  | ite {c s1 s2 κ d} : r.st = .run (.ite c s1 s2 :: κ) d → c a r.σ = none → CodeErr kd S a r
  | while {c s κ d} : r.st = .run (.while c s :: κ) d → c a r.σ = none → CodeErr kd S a r
  | enterNow {q e κ d} : r.st = .run (.enterNow q e :: κ) d → e.ev a r.σ = none → CodeErr kd S a r
  | raiseArg {ev e κ d} : r.st = .run (.raise ev e :: κ) d → e.ev a r.σ = none → CodeErr kd S a r
  | raise {ev e κ d} : r.st = .run (.raise ev e :: κ) d → (P.kind r.kind).on r.q ev = none →
      (P.kind r.kind).ignore r.q ev = false → (ev ≠ haltEv ∨ (P.kind r.kind).defer r.q ev = true) →
      CodeErr kd S a r
  | sendArg {et ev e κ d} : r.st = .run (.send et ev e :: κ) d →
      ((∀ t p, et.ev a r.σ ≠ some (.ref t p)) ∨ e.ev a r.σ = none) → CodeErr kd S a r
  | send {et ev e κ d t p v k} : r.st = .run (.send et ev e :: κ) d →
      et.ev a r.σ = some (.ref t p) → e.ev a r.σ = some v → kd t = some k →
      ((P.kind r.kind).snd ev = false ∨ p ev = false ∨ (P.kind k).recv ev = false ∨ P.fits ev v = false ∨
        SpecFail P S r.kind ev v) → CodeErr kd S a r
  | announce {ev e κ d} : r.st = .run (.announce ev e :: κ) d →
      (e.ev a r.σ = none ∨ (P.kind r.kind).snd ev = false ∨
        ∃ v, e.ev a r.σ = some v ∧ (P.fits ev v = false ∨ SpecFail P S r.kind ev v)) → CodeErr kd S a r
  | new {x k e κ d} : r.st = .run (.new x k e :: κ) d →
      (e.ev a r.σ = none ∨ (P.kind r.kind).creates k = false) → CodeErr kd S a r

inductive MErr (kd : Addr → Option Kind) (S : Sigma) (a : Addr) (r : Rec) : Prop
  | take {m b'} : r.st = .ready → CanTake (P.kind r.kind).buf (Acc P r) r.b m b' →
      (P.kind r.kind).on r.q m.ev = none → (P.kind r.kind).ignore r.q m.ev = false → m.ev ≠ haltEv →
      MErr kd S a r
  | code : CodeErr P kd S a r → MErr kd S a r

/-- `Γ → ↯` -/
def Err : Option Addr → Cfg → Prop
  | some a, c => ∃ r, c.M a = some r ∧ MErr P c.kd c.S a r
  | none, _ => False

/-- `Visible(s)` for the next statement of a machine, C1 -/
def Visible (kd : Addr → Option Kind) (a : Addr) (r : Rec) : Stmt → Prop
  | .send et ev _ => Observed P r.kind ev ∨ P.extraVis ev = true ∨
      ∃ t p k, et.ev a r.σ = some (.ref t p) ∧ kd t = some k ∧ split P k
  | .announce ev _ => Observed P r.kind ev ∨ P.extraVis ev = true
  | .new _ k _ => P.newVis k = true
  | .assertS _ => True
  | .assumeS _ => True
  | _ => False

/-- `Stop`, points (1) and (3), for `st = run(s; κ, d)` -/
def StopAt (kd : Addr → Option Kind) (a : Addr) (r : Rec) (s : Stmt) (d : Mode) : Prop :=
  (Visible P kd a r s ∧ d ≠ .fresh) ∨ ((∃ c, s = .assume c) ∧ d = .done)

open Reduction in
def Mode.phase : Mode → Phase
  | .fresh => .pre
  | .idle => .tent
  | .done => .post

open Reduction in
noncomputable def phaseR (kd : Addr → Option Kind) (a : Addr) (r : Rec) : Phase :=
  match r.st with
  | .run (s :: _) d => if StopAt P kd a r s d then .stop else d.phase
  | .run [] d => d.phase
  | _ => .stop

open Reduction in
noncomputable def phase : Option Addr → Cfg → Phase
  | some a, c => match c.M a with
    | some r => phaseR P c.kd a r
    | none => .stop
  | none, _ => .stop

noncomputable def sys : Reduction.Sys Cfg (Option Addr) := ⟨Step P, Err P, phase P⟩

/-- the same content, up to the order that the buffer kind cannot see -/
def BufEq : Buf → List Msg → List Msg → Prop
  | .bag, b, b' => b.Perm b'
  | .perSender, b, b' => ∀ a, b.filter (·.src = a) = b'.filter (·.src = a)
  | .queue, b, b' => b = b'

def Entry.vis : Entry → Prop
  | .msg _ ka t ev _ => Observed P ka ev ∨ P.extraVis ev = true ∨ ∃ t' k, t = some (t', k) ∧ split P k
  | .new _ _ k _ => P.newVis k = true

def RecEq (r r' : Rec) : Prop := r' = { r with b := r'.b } ∧ BufEq (P.kind r.kind).buf r.b r'.b

/-- `c'` is `c` up to buffer order and the order in `H` of operations that are not visible;
it may have more message faults left. -/
structure Le (c c' : Cfg) : Prop where
  M : ∀ a, match c.M a, c'.M a with
    | some r, some r' => RecEq P r r'
    | none, none => True
    | _, _ => False
  S : c'.S = c.S
  Hvis : c'.H.filter (Entry.vis P) = c.H.filter (Entry.vis P)
  Hsrc : ∀ a, c'.H.filter (·.src = a) = c.H.filter (·.src = a)
  φ : ∀ f, c.φ f ≤ c'.φ f
  φc : ∀ k, c.φ (.crash k) = c'.φ (.crash k)

end
end P
