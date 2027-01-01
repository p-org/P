# Formal Semantics of P 4

**Status:** proposal. [`SEMANTICS.md`](SEMANTICS.md) gives the same rules in words. If the two differ, that is a bug in one of them; report it rather than choosing. Three differences are known, from decisions of 2026-12-30 that this file and the Lean model do not have yet:

- **Faults are no longer in the language.** The rules below still have crashes, restarts, loss, duplicates and `durable` fields. For P 4, read them with `φ = 0`, `D = ∅` and no `restart` code. The theorems hold for every `φ`, so they cover this case.
- **A test has no setup code** (SEMANTICS 2.1a). Below, the setup code of `ε` may do more; for P 4, read it as one `new` that creates the main machine. What SEMANTICS calls the setup is the beginning of that machine's entry code. Section C3 defines it and says why it may run alone (Theorem 7).
- **`hide`, `rename` and declared interfaces** (Part B) are not in the language for now.

A function without a body and a constant without a value (SEMANTICS 10.19) add nothing here. For each choice of their meaning, the rules describe one program. A proof covers every choice that the axioms allow, and a test with its `define`s makes one.

- Part A defines machines and specs (monitors).
- Part B defines modules, following the ModP paper.
- Part C states what a checker must explore, with proofs, and says what is still unproved.

## Part A. Machines and specs

### A1. Names and values

```
e ∈ Event      K ∈ Kind (machine kinds)      S ∈ Spec      q ∈ State      x ∈ Var
a ∈ Addr = ℕ*                    machine addresses. ε is the test's setup code.
                                 a·k is the k-th machine that a created.
r ∈ Ref  = Addr × 𝒫(Event)       a reference: an address and the events it may be used to send
v ∈ Val                          numbers, strings, enums, options, tuples, collections, references
σ ∈ Store = Var ⇀ Val            fields and locals of one machine; elaboration makes names unique
```

`addr(a, P) = a` and `perm(a, P) = P`. Two references are equal if their addresses are equal. `refs(v)` is the set of references inside `v`.

Converting a reference to a declared interface type `I` limits it: `(a, P) : I  =  (a, P ∩ accepts(I))`. The types `machine` and `any` limit nothing.

**Expressions** have no effects. `⟦e⟧σ` is a value or `err` (SEMANTICS 10.5). Elaboration first moves calls, choices and `new` out of expressions, from left to right, into assignments to fresh variables. What stands to the left of such a part and could be changed by it is moved out as well, so `x + f()` uses the value that `x` had before `f` ran (SEMANTICS 10.1). Calls are then expanded or kept as frames of the continuation; the rules below do not depend on which.

### A2. Programs

```
s ::= x := e | x := choose e | x := $$ | assert e | assume e | if e then s̄ else s̄ | while e s̄
    | send e, ev, e | announce ev, e | x := new K(e)
    | goto q, e | raise ev, e | halt | receive { (evᵢ(xᵢ) → s̄ᵢ)  [idle → s̄₀] }
κ ::= s̄                          continuation: the statements still to run
```

A machine kind `K` has:

| | |
|---|---|
| `Q, q₀, σ₀` | states, start state, default values of the fields |
| `D ⊆ Var` | the `durable` fields |
| `β ∈ {bag, perSender, queue}` | its buffer |
| `R, W ⊆ Event`, `C ⊆ Kind` | what it receives, sends or announces, and creates |
| `entry(q), exit(q)` | code with one parameter, code without; both may be empty |
| `own(q)` | true if the entry code of `q`, after a `goto`, is a segment of its own: when it can lead back to `q` through `goto` and `raise` alone, with no `receive` on the way |
| `on(q) : Event ⇀ (x, s̄)` | handlers |
| `defer(q), ignore(q) ⊆ Event` | disjoint from each other and from `dom on(q)` |
| `idle(q)`, `restart` | optional code |
| `act(q)` | a set of `(g, fair?, s̄)`; the guard `g` reads only the machine's own fields |

`$` is `choose {false, true}`. `$$` takes the same steps as `$`, and A6 says how they differ.

`send all e₁, ev, e₂` is shorthand. For a set: evaluate `e₁` to `T`, then `ev`, then `e₂` to `v`, then `while T ≠ ∅ { t := choose T; T := T \ {t}; send t, ev, v }`. For a sequence, take the elements in order. So the theorems in Part C cover it.

A spec has states, handlers, `ignore`, entry and exit code, and sets `hot` and `cold` of states. Its code contains no `send`, `announce`, `new`, `receive`, `choose`, `assume` or `halt`. `obs(S)` is the set of events it observes and `scope(S)` the set of kinds it watches (B5).

A spec with parameters stands for one spec per use in the test: `check S(1), S(2);` gives two elements of `Spec`, with the same code and states. The arguments are values, computed before the first step, and each use has them in its first store. No statement assigns to a parameter.

### A3. Configurations

```
Γ = ⟨M, Σ, H, φ⟩   or   ↯ (error)

M : Addr ⇀ (K, q, σ, st, b, n, i)     n = machines created so far
                                      i = the argument of the start state's entry code while that
                                          code has not finished; • afterwards
Σ : Spec → (q, σ)
H : a sequence of  (a → t, ev, v)     every send and announcement, in order (t = – for announce)
φ : Fault → ℕ                         faults still allowed

st ::= enter(v)                       entry code of q is pending: a new machine, or own(q)
     | ready
     | run(κ, d)                      in a segment; d = true after its first visible operation
     | put(m, t, κ)                   between showing m to the specs and putting it in t's buffer
     | wait(cases, κ)                 blocked in receive
     | crashed | halted

m = (a, ev, v)                        a message and its sender
b : a finite sequence of messages     in order of entering
```

`Γ` is **quiet** if no machine has status `run` or `put`. `M[a.st := …]` updates one component; what a rule does not mention stays the same.

**What can be taken.** `acc(a)` is the set of positions in `b` with a message machine `a` could take now:

```
st = ready          :  ev ∉ defer(q)
st = wait(cases, κ) :  ev ∈ dom cases  or  ev = halt
otherwise           :  none

can(a) =  acc(a)                                                          if β = bag
          { i ∈ acc(a) | no j < i in acc(a) from the same sender }        if β = perSender
          { min acc(a) }                                                  if β = queue
```

`can(a) = ∅` exactly when `acc(a) = ∅`, whatever `β` is.

### A4. Specs

`Σ ⊢ (a, ev, v) ⇓ Σ'` runs every spec `S` with `ev ∈ obs(S)` and `kind(a) ∈ scope(S)`, one after another:

```
S in (q, σ):   ev ∈ ignore(q)              →  unchanged
               on(q)(ev) = (x, s̄)          →  run s̄ from σ[x := v] to its end
               otherwise                   →  ↯
```

Code runs by the local rules of A5. `goto q', w` runs `exit(q)`, moves to `q'` and runs `entry(q')` at once. `raise` runs the new handler at once. Specs do not read each other, and their code is deterministic, so the order of the specs matters only for which error is reported. A spec that never finishes has no `Σ'`; a checker reports that as a limit.

### A5. Steps

`Γ → Γ'` is the union of the rules below. All rules are for a machine `a` with components `(K, q, σ, st, b, n, i)`.

**Starting a segment**

```
Entry     st = enter(v)                                      →  st := run(entry(q)(v); fin, false)
Take      st = ready,  j ∈ can(a),  b[j] = (_, ev, v)
            on(q)(ev) = (x, s̄)                               →  remove j; st := run(s̄[x := v], false)
            ev ∈ ignore(q)                                   →  remove j
            ev = halt, no rule for it in q                   →  remove j; st := run(halt, false)
            otherwise                                        →  ↯
Resume    st = wait(cases, κ),  j ∈ can(a),  b[j] = (_, ev, v)
            cases(ev) = (x, s̄)                               →  remove j; st := run(s̄[x := v]; κ, false)
            ev = halt, not in cases                          →  remove j; st := run(raise halt, false)
Idle      st = ready, acc(a) = ∅, idle(q) = s̄                →  st := run(s̄, false)
          st = wait(cases, κ), acc(a) = ∅, cases(idle) = s̄   →  st := run(s̄; κ, false)
Act       st = ready, (g, _, s̄) ∈ act(q), ⟦g⟧σ = true        →  st := run(s̄, false)
                                          ⟦g⟧σ = err         →  ↯
```

A checker may report a guard that fails as soon as the machine is ready, because this step is then possible.

`fin` marks the end of entry code. It sets `i := •`. It also takes effect if the entry code ends early by `goto` or `raise`.

**Local steps**, for `st = run(s; κ, d)`

```
x := e, if, while                 as usual, using ⟦e⟧σ;  err  →  ↯
x := choose e      w ∈ ⟦e⟧σ   →  x := w;  an empty set  →  ↯
assert e           true  →  continue;   false  →  ↯
assume e           true  →  continue;   false  →  no step: the run is discarded
                   (assertions and `assume` may also read Σ; they are then Visible, see C1)
receive cases             →  st := wait(cases, κ)
goto q', e                →  κ is dropped; run exit(q); then evaluate e, q := q', locals reset, and
                             q' has no entry code        →  st := ready
                             own(q')                     →  st := enter(⟦e⟧σ)
                             otherwise                   →  st := run(entry(q')(⟦e⟧σ); fin, d)
raise ev, e               →  κ is dropped;
                             on(q)(ev) = (x, s̄)          →  st := run(s̄[x := ⟦e⟧σ], d)
                             ev ∈ ignore(q)              →  st := ready, locals reset
                             ev = halt, no rule for it   →  st := run(halt, d)
                             otherwise                   →  ↯
halt                      →  run exit(q); then st := halted, b := empty
(κ empty)                 →  st := ready, locals reset
```

A run in which some machine is stopped at a false `assume` is discarded: nothing after that point counts. Errors reached before it do. "No rule for it" means that `q` neither handles, ignores nor defers the event. The exit code of a `halt` may not contain `goto`, `raise` or `halt`.

**Visible steps**, for `st = run(s; κ, d)`

```
Send      s = send e₁, ev, e₂,   ⟦e₁⟧σ = (t, P),   ⟦e₂⟧σ = v,   t ∈ dom M
            ev ∉ W(K)  or  ev ∉ P  or  ev ∉ R(kind(t))  or  v does not fit ev   →  ↯
            Σ ⊢ (a, ev, v) ⇓ ↯                                                  →  ↯
            Σ ⊢ (a, ev, v) ⇓ Σ'                                                 →
                 Σ := Σ';  H := H·(a → t, ev, v)
                 split(t)      →  st := put((a, ev, v), t, κ)
                 otherwise     →  deliver((a, ev, v), t);  st := run(κ, true)
Put       st = put(m, t, κ)    →  deliver(m, t);  st := run(κ, true)
Announce  s = announce ev, e   →  as Send without a target: checks W(K) and the payload, runs the
                                  specs, H := H·(a → –, ev, ⟦e⟧σ), st := run(κ, true)
New       s = x := new K'(e),  K' ∉ C(K)   →  ↯;   otherwise
                               →  M := M[a·n ↦ (K', q₀, σ₀, enter(⟦e⟧σ), empty, 0, ⟦e⟧σ)]
                                  x := (a·n, R(K'));  n := n+1;  st := run(κ, true)

split(t)      ⇔  β(kind(t)) = queue, or kind(t) has `on idle` or `case idle` anywhere
deliver(m,t)  =  append m to b(t);  nothing if t is halted
```

If the start state has no entry code, the new machine is `ready` with `i = •`.

If `K'` has parameters `p₁ … pₖ`, then `e` is the tuple of the arguments, the new store is `σ₀[p₁ ↦ v₁, …, pₖ ↦ vₖ]` with `(v₁, …, vₖ) = ⟦e⟧σ`, and the entry code has no argument: `enter(•)` and `i = •`. No statement assigns to a parameter.

**Faults**, only for `φ > 0`, which they reduce by one. Restarting is free.

```
Crash     st ∉ {crashed, halted}   →  q := q₀;  σ := σ₀ with σ(x) kept for x ∈ D;  st := crashed
                                      if st = put(m, t, κ), first deliver(m, t)
Restart   st = crashed, K has restart  →  st := enter(i)                     if i ≠ •
                                          st := run(restart, false)          if i = •
Lose      remove one message of the named event from b
Dup       insert a copy of such a message somewhere after it in b
```

### A6. Runs

- **Start.** Specs run their entry code. Then the setup code runs as machine `ε`, without any other step in between, to its end. That gives `Γ₀`. `Reach` is every `Γ` with `Γ₀ →* Γ`.
- **Safety.** The program is safe if `↯ ∉ Reach`, every quiet `Γ ∈ Reach` satisfies the invariants, and no end point is a deadlock.
- **End points.** A step is *required* if it is not `Act` for a plain action, `Crash`, `Restart`, `Lose` or `Dup`. `Γ` is an end point if no required step is possible. It is a deadlock if some machine has status `wait`. It is a liveness bug if some spec is in a `hot` state.
- **Fairness.** Let `a` be quiet at a position if its status is `ready` or `wait`. An infinite run is fair if:
  - a machine with status `enter`, `run` or `put` eventually takes its next step;
  - for each `fair` action and each `Idle` step of `a`: if `a` is quiet infinitely often, and the step is possible at all but finitely many of those positions, it is taken infinitely often;
  - for each message: if taking it is possible infinitely often, it is taken. Equal messages in a buffer are told apart by when they entered it.
- **Liveness.** A fair infinite run is a bug if some spec is in a `hot` state infinitely often and in a `cold` state only finitely often. The state of a spec is observed after every `⇓`.
- **Liveness with `$$`.** Each `$$` is a toss of a coin. Its result is independent of all steps before it, and both results have a positive probability. A *scheduler* decides everything else: the next step and the results of `choose` and `$`. It knows the steps so far, but not the results of later tosses. The program is live if, for every scheduler, a run that is a bug as above has probability 0. Without `$$`, each scheduler gives one run, so this is the same as having no such run. In a finite state space, a bug is a set of states that a fair run can go round in for ever, whatever the results of the tosses made there.

## Part B. Modules

### B1. What a module is

```
P = (I, L, EP, IP)
I  : Name ⇀ Kind                 the machines it contains, by name
L  : Name → Name ⇀ Name          for the machine called i, what `new x` creates
EP ⊆ Event,  IP ⊆ Name           hidden events and hidden machines
```

Everything else follows from the code:

```
ER(P) = ⋃ R(K) \ EP     ES(P) = ⋃ W(K) \ EP       over K ∈ codom I
IC(P) = { L(i)(x) | i ∈ dom I, x ∈ C(I(i)) }
A(ev) = the permission sets that a payload of ev can carry, by its declared type
```

`R`, `W` and `C` are inferred, or declared and then checked by the rules `Send`, `Announce` and `New`. The event `halt` is never in `ES`: everybody may send it. Hidden names are renamed apart when two modules are combined, so two modules may each hide their own `Timer`.

### B2. Building modules

`P ok` means that `P` is well formed. Write `X △ Y` for the elements in exactly one of the two sets.

```
Primitive   { K₁, …, Kₙ }              I(Kⱼ) = Kⱼ, L the identity, EP = IP = ∅

Interface   interface J for K accepts E'
              requires E' ⊆ R(K).  A reference made through J has permission E'.

Hide event  hide E' in P               EP := EP ∪ E'
              requires  E' ⊆ ER(P) ∩ ES(P)
                        accepts(x) ∩ E' = ∅   for x ∈ IC(P) △ dom I
                        P' ∩ E' = ∅           for ev ∈ (ER(P) ∪ ES(P)) \ E', P' ∈ A(ev)

Hide machine  hide N in P              IP := IP ∪ N      requires  N ⊆ dom I ∩ IC(P)

Rename      rename i to i' in P        i replaced by i' in I, L and IP
              requires  i ∈ dom I ∪ IC(P),  i' new to P,  accepts(i) = accepts(i')

Replace     replace i with K' in P     I(i) := K'
              requires  the same constructor payload
              then ER, ES and IC are computed again, and P's hide conditions are checked again

Compose     compose P, Q               all components joined
              requires  dom I_P ∩ dom I_Q = ∅                                          (c1)
                        no hidden event of one is visible in the other                 (c2)
                        accepts(x) has no hidden event, x ∈ (dom I_P △ IC_P) ∪ (dom I_Q △ IC_Q)  (c3)
                        no visible event can carry permission for a hidden one         (c4)
                        IC(P) ∩ IC(Q) = ∅                                              (c5)
                        ES(P) ∩ ES(Q) = ∅                                              (c6)

Union       union P, Q                 as Compose with (c2) to (c4) only, and in place of (c1):
                        I_P and I_Q agree on names that both contain
```

`Replace` does not ask for `accepts(i) ⊆ R(K')`, because what is left unused in `P` can be the sender of an event that only the old machine needs: an abstract server has no storage, so it gets no answers from one. The system of a test is where all senders are known. There, for every machine that can be created and every `send` of it to a target of type `i`, the event has to be in `R(I(i))` or it is a compile error. A target of type `machine` is left to the run, where an event that nobody takes is an error anyway.

These are the paper's rules, with four changes: `replace` and `union` are new, permissions come from inferred sets, `announce` counts as sending, and hidden names are renamed apart.

### B3. A module on its own

A module runs with an unknown environment. For comparing modules, a machine is named `(i, k)`: the `k`-th visible creation of the name `i`. Labels are

```
ℓ ::= τ                     a step nobody outside can see
    | new i(v)              a visible creation
    | (t, ev, v)            a visible send to a target that is `bag`; t = – for announce
    | (a, t, ev, v)         a visible send to a target that is `perSender`
```

The steps of A5 are taken by machines of `P`. Their labels are `τ`, except:

- `Send` and `Announce` with `ev ∉ EP` carry the send label. The target may be outside `P`; then nothing is put in a buffer.
- `New` with `L(i)(x) ∉ IP` carries `new`. The machine may be outside `P`; then only its number is used up.

The environment adds these steps. They are allowed only for actions that `P` itself never performs:

```
EnvSend      ev ∉ ES(P) ∪ EP, the target is a machine in P with ev ∈ R, no reference in v gives
             permission for an event in EP       →  label as for Send;  v enters the buffer
EnvElse      ev ∉ ES(P) ∪ EP, the target is not in P, or the event is announced
                                                 →  label as for Send;  nothing changes
EnvNew       i ∉ IC(P) ∪ IP                      →  label new i(v);  the machine starts if i ∈ dom I
```

`traces(P)` is the set of label sequences of its runs, without `τ`. `Σ_P` is the set of labels `P` can take part in:

- `new i(v)` for `i ∉ IP`;
- sends and announcements of `ev ∈ ES(P) ∪ ER(P)`.

> **A gap in the paper.** `EnvElse` is not in Figure 7 of the ModP paper as I read it (I did not have the appendix). Without it, Theorem 5.1 fails as printed. Let `P` contain `A` and `B`, where `A` sends `e` to `B`, and let `Q` contain only `C`, which also accepts `e`. The composition has the trace `(B, e, v)`. That label is in `Σ_Q`, but `Q` has no step for it.

### B4. Refinement

`P ≼ Q` if `Σ_Q ⊆ Σ_P`, every output of `Q` is an output of `P`, and for every `π ∈ traces(P)`, the part of `π` in `Σ_Q` is in `traces(Q)`.

`refines Q` in a test compares the two systems after the same setup code. Payloads are compared after renaming hidden machines consistently on each side.

### B5. Specs and tests

- `check S in Q`, in a test with `system P`, sets `scope(S)` to the names in `dom I_Q`. It requires `dom I_Q ⊆ dom I_P` and `obs(S) ⊆ ES(Q) ∪ EQ`. If another part of `P` also contains a name `i ∈ dom I_Q`, it requires `obs(S) ∩ W(I_P(i)) = ∅`. Plain `check S` uses the whole system.
- A test `{ system P; … }` requires `IC(P) ⊆ dom I`, and that the setup code creates only names in `dom I`. The setup code is a module of its own when conditions (c1) to (c6) are checked.
- A spec with `obs(S) ⊆ ES(P)` is a property of `traces(P)`: `⇓` runs once for each label, in the order of the labels. This is why refinement preserves safety specs.

## Part C. What a checker must explore

### C1. The switches

A checker may run one machine for several steps without trying the others. It must stop (try every other step) at these points of a segment:

```
Visible(s)  for a send or announce     if ev ∈ obs(S) for some spec with kind(a) ∈ scope(S), or `before`
                                       uses ev, or the step has a label in a refinement test
            for a send to t            if split(t)
            for new                    in refinement tests
            for assert and assume      if they read Σ; they also set d := true
Stop        (1) before s with Visible(s), unless d = false and the segment did not start with Idle
            (2) at status put
            (3) before any other assume, if d = true
            (4) at the end of the segment, at receive, and at enter
Crash points: before every send, announce, new, assume, halt and write to a durable field,
              before the step that sets i to • (the end of the start state's entry code), and
              before the step that sets st := halted (after the exit code).
              Offering a crash there does not require trying other machines there.
```

`→ᴿ` is the relation that runs a machine from one stop to the next.

### C2. Theorem: nothing is missed

**Theorem 1.** Assume that every segment ends. (`own` is there for this: without it, entry code that does `goto` to its own state would never end.) Then

1. for every quiet `Γ ∈ Reach`, `→ᴿ` reaches a configuration with the same machines, the same specs, the same order in `H` of all `Visible` operations, the same buffers up to an order that the buffer kind cannot see, the same number of crashes left, and at least as many losses and duplications left;
2. `↯ ∈ Reach` if and only if `→ᴿ` reaches `↯`;
3. the same holds for every end point.

Here crashes may happen at any time. If a checker offers them inside a segment only at the crash points, (2) still holds, and (1) holds if `↯ ∉ Reach`. Otherwise it may report the error in place of a crash that came just before it.

**This theorem is proved in Lean** (`semantics-tests/lean`, `P.theorem1` and `P.crash_points`).

**Proof idea.** This is Lipton's reduction. Take steps `x` and `y` of different machines, `x` first. `x` is a *right mover* if doing `y` first gives the same result. `y` is a *left mover* in the same situation.

| Step of `a` | Kind of mover | Why |
|---|---|---|
| Local steps | both | They touch only `a`. |
| `New` | left | The new address comes from `a`, not from a global counter. It is not a right mover, because the new machine may act next. |
| `Entry`, `Take`, `Resume`, `Act` | right | Other machines can only add messages to `b(a)`, at the end. In `can`, the message taken stays available: any message for `bag`, the oldest for `perSender` and `queue`. Guards read only `a`. |
| `Restart` | right | Only `a` changes. |
| `Idle` | not a right mover | Another machine may add a message, and then `Idle` is no longer possible. |
| `Send` with `Visible` false | left | The specs do not change. The target is `bag` or `perSender`, has no idle code, and no one else's message comes from sender `a`. An extra message never makes a step impossible. A duplicate made earlier may stand right behind its original, so it does not matter that `a`'s next message is already there. |
| `Send` with `Visible` true, `Announce`, `Put` | neither | The order is seen by a spec, a `queue` or an idle test. |
| `halt` | left | Later messages to `a` are dropped instead of discarded with the buffer, and are not `received` either way. A loss or duplication in that buffer is no longer possible, so its limit stays unused. |
| `Crash` | left | Buffers are kept. |

So the part between two stops has the form *right movers, at most one other step, left movers*. After an `Idle` step the first visible operation is a stop, so `Idle` stands alone. In an execution of `→`, move the steps of each part next to each other, towards the step in the middle. The result is an execution of `→ᴿ` with the same last configuration. That gives (1) and (3), where every machine is at a stop.

For (2), let `a` make the error while other machines are in the middle of a part. If such a part has only right movers or an `Idle` step so far, leave it out: nothing after it depends on it. (After a `new` this does not apply.) Otherwise let it run on to its next stop. It gets there, because segments end and an `assume` that could block is a stop. The steps added are left movers, so the error of `a` is still possible, unless the added steps fail first. That is an error too. ∎

**What the conditions mean in practice**

- (2) promises *an* error, not the same one. `expect violation X` needs `→`, or a proof that `X` is still found.
- A segment that never ends must be reported as a limit, not skipped.
- The theorem covers every search that visits all `→ᴿ` steps. Partial-order reduction, symmetry and state hashing each need their own argument on top. Two steps of `→ᴿ` are independent only if they run no common spec, touch no common buffer in a way its kind can see, and share no fault limit.
- Random testing never gives this guarantee. It may only report bugs, or that it found none in *n* runs.

### C3. Other results

**Theorem 2 (one step per handler).** If no kind has idle code, all buffers are `bag` or `perSender`, no `assume` follows a visible operation, and every segment ends, no machine code reads specs, then letting each segment (or each prefix of it that ends in a crash) run without interruption reaches every quiet configuration, up to `Σ` and the order of `H`. It reaches `↯` exactly when the program without its specs does. Everything else it reaches is reachable too, unless the program fails. **Proved in Lean** (`P.theorem2`), from Theorem 1 with `Visible` always false.

**Theorem 3 (buffers).** Replace `queue` by `perSender`, or `perSender` by `bag`. Every quiet configuration, end point and error of the first program is one of the second, up to the order inside buffers. **Proved in Lean** (`P.theorem3`): `can` for the first is a subset of `can` for the second, and `acc = ∅` does not depend on `β`. This says nothing about fair runs.

**Theorem 4 (composition is intersection; ModP 5.1).** For well-formed `P`, `Q` and `compose P, Q`, without idle code and without `queue` targets of visible messages: `π ∈ traces(P ∥ Q)` if and only if `π[Σ_P] ∈ traces(P)` and `π[Σ_Q] ∈ traces(Q)`. *Idea:* by (c5) and (c6) each label is an output of at most one side, and the other side can always accept it (`EnvSend`, `EnvElse`, `EnvNew`). So the two runs can be merged along `π`. For `queue`, `Put` happens after the label, so `π` does not fix the order in the buffer.

**Theorem 5 (ModP 5.2 to 5.4).** Under the same conditions, `R ≼ Q` implies `P ∥ R ≼ P ∥ Q`, and the circular rule for testing components holds. This follows from Theorem 4 as in the paper.

**Theorem 6 (entry code).** Let `P'` be `P` with `own(q)` true for every state, so that the entry code after a `goto` is always a segment of its own. Assume that the parameter of entry code is never a `durable` field. Then

1. `P` can fail if and only if `P'` can;
2. every quiet configuration of `P` is one of `P'`, and every quiet configuration of `P'` with no entry code pending is one of `P`, each with the same specs and the same `H`;
3. both have the same end points.

**Proved in Lean** (`P.theorem6`). *Idea:* starting entry code changes only its own machine and depends on nothing else, so it can always follow the `goto` directly. No assumption about segments ending is needed, and it holds for any choice of `own`.

So the choice matters in one place only: `P'` has extra quiet configurations, between a `goto` and the entry code, and there an invariant may be false. An invariant proved for `P'` holds for `P`. It says nothing about fair infinite runs.

**Theorem 7 (setup).** Let `m` be the main machine, and assume that every segment ends and that no assertion or `assume` reads `Σ`. A configuration is *in the setup* if `m` is in its first segment, has done no `Send` or `Announce` in it, and is not at a false `assume` with other machines present. Let `→ˢ` be `→` without the steps of other machines in the setup. Then `→ˢ` reaches

1. the same quiet configurations, with the same specs and the same `H`, and the same end points;
2. `↯` if and only if `→` does.

*Idea:* in the setup `m` does only local steps and `New`. By the table in C2 these are left movers. So in an execution of `→`, move every step that `m` does in the setup in front of all steps of other machines. The result is an execution of `→ˢ` with the same last configuration. If the execution stops with `↯`, or in the middle of the setup, let `m` go on to the end of the setup first. It gets there, because segments end and a false `assume` ends it.

- The exception for `assume` is needed. Without it `new A(); assume false;` never shows a bug in the entry code of `A`.
- The theorem says nothing about infinite runs. If segments may go on for ever, `→ˢ` has runs in which other machines never move. For fairness (A6), a machine that has status `enter` in the setup must still take its next step eventually. So these runs are not fair, with `→ˢ` as with `→`.
- In a refinement test `New` has a label, so it is not a left mover, and this does not apply.

### C4. How sure is each part?

| Claim | Evidence |
|---|---|
| A3 to A5 | An interpreter of these rules (`semantics-tests/reference_interpreter.py`) explores every interleaving. It leaves out permissions. |
| Theorem 1 | **Proved in Lean**, for every start that well-formed setup code leaves. Not proved: end points when crashes are offered only at the crash points. Also about 1,150 random programs with crashes, loss and duplication, plus several hundred others. Without stops (2) and (3), without the exception for `Idle`, with duplicates only at the end, or without the last crash point, the same tests find small counterexamples. |
| Theorem 2 | **Proved in Lean.** Also random programs; there is a counterexample with `assume`. |
| Theorem 3 | **Proved in Lean**, and random programs. |
| Theorem 6 | **Proved in Lean**, and random programs. |
| Theorem 7 | The idea above. Not proved in Lean. Tested on about 2,600 random programs whose main machine creates the others: `fuzz SETUP,SETUP-idle,SETUP-fix,SETUP-verdict,SETUP-assume,SETUP-actions 500`. `scripts/setup_vs_p.py` compares `p check` with the interpreter for all three kinds of buffers: no difference on about 1,650 programs, most of them with actions and half of them with a bug. For programs with `assume`, only the verdict was compared. The rule without the exception for `assume`, and one that lets the setup go past the first `send`, fail at once (`X-setup-assume`, `X-setup`). |
| Theorems 4 and 5 | The idea above, and simulation of a few small systems. The paper proves them for its own rules. |
| Fairness | One small family of programs. |

**What the Lean proofs cover.** Part A without fairness and liveness. The proofs use no `sorry` and only Lean's three standard axioms. Expressions are functions that cannot invent references, and the code of a spec is a function that may fail, so a spec that never finishes is not modelled. Part B is not covered.

**What they do not show.** They are about these rules, not about the Rust code. The link to the checker is testing: it must agree with an explorer of these rules on random programs.
