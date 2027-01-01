# P 4 Execution Rules

**Status:** proposal. [`FORMAL_SEMANTICS.md`](FORMAL_SEMANTICS.md) states the same rules formally, except for three decisions of 2026-12-30 that it lists at the top. This is the one definition that the checker, the emitted Rust, PObserve and Lean must all follow. The language update plan (not published yet) says what the language looks like; this file says what a program does. [`P4_EXAMPLE_TWO_PHASE_COMMIT.md`](P4_EXAMPLE_TWO_PHASE_COMMIT.md) shows one model in the new syntax.

**[D]** marks a decision by the project owner. **[P3]** marks behaviour taken from the P 3 checker. A rule marked **tested** held on hundreds of small random programs in a reference interpreter that explores every interleaving (`semantics-tests/`). That is evidence, not proof. The main results are also proved in Lean; see `FORMAL_SEMANTICS.md`, C4.

## 1. State

- **A machine** has a kind, a name, a current state, fields, a buffer, and a status: starting, ready, running, waiting in `receive`, or halted.
- **A machine or spec without `state` blocks**, with its handlers directly in its body, has one state, which is its start state. It has no name in the program; traces call it `start`.
- **A message** has a sender, target, event and payload, a position in the global send order, and a mark that says whether its target has taken it.
- **A machine's name** is its creator plus how many machines that creator had made before. It is not a global counter, because a counter would reveal the schedule.
- **Also part of the state:** each attached spec, and the history of sends and announcements.

## 2. Steps

- **2.1 Segments.** A machine takes input only when it starts a handler, starts its first entry code, fires an action, runs `on idle`, or resumes a `receive`. From one such point to the next is a *segment*. Nothing another machine does can change what a segment computes, except through an assertion or `assume` that reads a spec's state. **[D]**
- **2.1a Start of a test.** The test starts the specs it checks (5.1), then creates its main machine, with the arguments the test gives, and does nothing else. **[D]** The *setup* is the first segment of the main machine, up to its first `send` or `announce`. A `send all` ends it at its first `send`, and one without targets does not end it. It includes code reached by `goto` or `raise`, unless that entry code is a segment of its own (2.5b). No other machine runs before the setup ends. So the setup creates the system, and only then do its parts run. **[D]**
  - **Nothing is lost.** What the machines created so far could do earlier commutes with the rest of the setup. **Tested** on about 2,600 random programs, with and without the rule: same states, spec orders, ends and verdicts.
  - **A false `assume` ends the setup too**, if there are other machines by then. They run before the run is discarded, as 2.9 asks. In `n = choose(3); new A(n); assume n != 2;`, a bug that A shows for `n == 2` is found. To leave a case out completely, write the `assume` before the `new`. A true `assume` changes nothing. On a run that a false `assume` is about to discard, `init` conditions, axioms and invariants are not evaluated.
  - **The setup has to end**, like every segment. In `new A(); while ($) { }` it may go on for ever. But A is only held back by the rule above. Fairness (8.2) counts it as able to run, so such a run is not fair and shows no liveness bug.
  - **To check when they arrive:** an assertion that reads a spec's state has to end the setup like a `send`, because the machines created so far could have changed that state. In refinement tests the order of creation is visible, so there the claim has to be shown again.
- **2.1b Arguments in a test** are computed once, before anything runs. Their code has no effects: it cannot send, create, choose, print or assert. If an argument has no value, for example because it divides by zero, every run of the test fails at its start. **[D]**
- **2.2 Interleaving.** `send`, `announce` and `new` are the *visible operations*. Other machines may run before any of them. **[D]** They may also run before an `assume`, and before an assertion that reads shared state. `choose` and `$` are not such points.
- **2.2a `send all ts, e, x`** evaluates `ts`, `e` and `x` once, in this order and also if there are no targets. Then it does one `send` per machine: in order for a `seq`, in any order for a `set`. **[D]** Other machines may run between these sends. If the switch before a `send` (see the list below) is needed only for some targets, a checker may send to the others first and in one fixed order. **Tested.**
- **2.3 Specs at a send.** A `send` or `announce` runs every attached spec that observes the event, one after another, to completion, before anything else in the system happens. **[D] [P3]**
- **2.4 Then the message enters the buffer.** If the target has a `queue` buffer, or its kind has `on idle` or `case idle`, other machines may run between 2.3 and this. This switch is never skipped. **[P3]**
- **2.4a A target that takes the event.** A state takes an event if it handles, defers or ignores it, and code takes it with a `receive` case. If the type of a target says which machine it is, and that machine takes the event nowhere, the `send` is a compile error (E0316). **[D]** `halt` and ghost messages need no handler. Behind a target of type `machine` can be any machine, so such a `send` can fail only when the message arrives.
- **2.5 `goto s, x`** ends the handler. In the same segment, the exit code runs, then the `with` function. Then the entry code of `s` runs, still in the same segment. **[D]** Specs see the same orders, the same programs fail, and runs end the same way as if the entry code were a segment of its own. This is proved in Lean (`FORMAL_SEMANTICS.md`, Theorem 6).
- **2.5b Loops.** **[D]** If the entry code of `s` can lead back to `s` through `goto` and `raise` alone, with no `receive` on the way, it is a new segment, and the machine takes nothing before it. Otherwise that segment would never end. A checker should warn about such a loop and suggest an `action`; in proofs it is fine.
- **2.5a** `return` inside a `receive` case ends the whole handler. **[P3]**
- **2.6 `raise e`** ends the handler. The same machine handles `e` at once, in the same segment. Specs do not see it. If the state ignores `e`, nothing happens. If the state defers `e` or has no handler for it, that is an error. **[D]** (P 3 silently drops a deferred one.)
- **2.7 `new M(x)`** gives the name at once. M's parameters have their values from then on, and never change. Arguments are evaluated from left to right as written; named arguments may be in another order than the parameters only if they just read. M's entry code is M's own first segment.
- **2.7a Replaced machines.** In a test whose system has `replace A with B in M`, `new A(x)` creates a B. It has the type `A` and the name `A` for everyone else, and it counts as an `A` wherever machines are listed by name (5.1b). B's code runs, with B's buffer. B needs the same parameters as A. It does not have to take everything that A takes: A may get answers from helpers that B never creates. The system of each test decides: if a machine that can be created there sends an event to a target of type `A`, and B takes that event nowhere, it is a compile error (E0401), as in 2.4a. **[D]**
- **2.8 `halt`.**
  - `raise halt` follows the current state's rule for `halt`. If there is none, the exit code runs and the machine stops for good. **[P3]** Its buffer is discarded. Later sends to it are dropped, but specs still see them.
  - `send m, halt` is an ordinary message. A state may handle, ignore or defer it. Otherwise the machine halts as above.
  - A machine waiting in `receive` also takes `halt`. The rest of the waiting handler is abandoned, then the current state's rule for `halt` applies. **[P3]** If the state defers `halt`, that is an error. (P 3 abandons the `receive` and drops the `halt`.)
- **2.9 `assume c`** with `c` false ends the run without a verdict. Bugs found before it still count. If every run ends this way, the result is not PASS.

**What a checker may skip.** Trying a switch before every visible operation is correct but slow. A checker needs the switch only: **(proved in Lean)**

- before a `send` or `announce` whose order matters to someone: a spec observes the event, an invariant or `reachable` uses it with `before`, or it is visible in a refinement test;
- before a `send` to a `queue` target, or to a kind with `on idle` or `case idle`;
- before `new`, in refinement tests only;
- before an `assume` that follows a visible operation;
- before an assertion or `assume` that reads shared state. For this list it counts as a visible operation.

The first of these in a segment may be skipped too, except in a segment started by `on idle` or `case idle`. "First" means that no `send`, `announce` or `new` came before it.

If a segment fails, a checker that skips switches may report that failure instead of another bug. The verdict is the same. `expect violation X` therefore needs every switch.

## 3. Buffers

- **3.1** Each machine has a `bag` (the default), `perSender` or `queue` buffer. **[D]**
- **3.2 What can be taken.** Only a ready or waiting machine takes messages. Skip messages the machine cannot take now: deferred ones or, in `receive`, those that match no case and are not `halt`. Then `bag` offers any message, `perSender` the oldest from each sender, and `queue` the oldest. "Oldest" follows the order of entering the buffer. `halt` is a message like any other, so in a `bag` it can overtake messages sent before it. **[D]**
- **3.3** Taking a message with no handler is an error, except `halt`.
- **3.4 Each kind allows more than the one before:** `queue`, then `perSender`, then `bag`. This covers machine states, messages, errors, deadlocks and what specs see. **Tested.** For liveness: with any of the three, a message that can be taken again and again is taken (8.3), so a fair run with `queue` or `perSender` is also a fair run with a `bag`. A liveness property that holds with a `bag` therefore holds with all three. This is argued, not proved or tested.
- **3.4a A model says which kind a machine has** with `[buffer = queue]` after its name. **[D]** Until all models are converted, `p check` uses `queue` for machines without it; `--default-buffer <kind>` changes that for one run. A spec has no buffer.
- **3.4b Equal messages** (same sender, event and payload) in one buffer cannot be told apart, so it makes no difference which one is taken.
- **3.5 `on idle`** and `case idle` start only if no message can be taken. A message may arrive after it starts, before its first visible operation.

## 4. Actions

- **4.1** An action belongs to a state. It may fire when the machine is ready in that state and its `when` condition holds. Ready means not running, not waiting in `receive`, and no entry code pending. **[D]**
- **4.2** `when` reads only the machine's own fields, with no choice and no effects. A condition that fails, for example because an index is out of range, is an error of the step that made the machine ready.
- **4.3** A plain action may never fire. A `fair action` follows section 8.

## 5. Specs

- **5.1** Specs have no buffer and cannot send or create. They run only at 2.3 and at the start of a test, before its main machine is created.
- **5.1a** `check S(1), S(2);` runs two instances of `S`. Each has its own state, and its own parameters, which never change. A test runs only the specs that it checks, and the compiler warns about a test without any. **[D]**
- **5.1b `check S in M;`** runs S only for what the machines listed in M send or announce. Machines are matched by the name they were created under, so if the system has a replacement for one of them (2.7a), S sees what the replacement sends. If a machine of M is also listed in another module of the system, and it can send something that S observes, that is an error, because its instances cannot be told apart. A log does not say who sent an event, so `p observe` refuses such a spec. **[D]**
- **5.1c `specs G = S, T(1);`** gives a list of specs a name. `check G;` means `check S, T(1);`. **[D]**
- **5.2** A spec's own `goto` and `raise` finish at once, entry code included.
- **5.3** A spec with no handler for an event it observes is an error, unless its state ignores the event. **[P3]** A spec sees only `send` and `announce` from the modules it is attached to. It never sees `raise` or deliveries. `check S in M` requires that M can send everything S observes. **[D]**
- **5.4 `hot` and `cold`** are judged after every 2.3, not only at the end of a handler.

## 6. Invariants

- **6.1** Invariants are checked when no machine is in the middle of a segment. A machine whose action waits before a `send` is in the middle of one. A machine whose entry code has not started yet, because it is new or in a loop (2.5b), does not prevent it. The first such state is the one after the setup (2.1a). A run whose setup was ended by a false `assume` has none.
- **6.2 `forall (m: M)`** covers every machine that has been created, including halted ones, but not machines with a field that was never assigned and that the property reads. A comparison with `default(M)` asks whether the field has a value, so it leaves no machine out. Parameters, and fields with a value in their declaration, have one from the start. Halted ones keep their last fields. `M` names the code that runs: with `replace A with B in Q` (2.7a) or the binding `B -> A` in a test, `new A()` creates a machine that `forall (b: B)` covers and `forall (a: A)` does not.
- **6.2a A property that reads a spec** (`S.x`, a parameter `S.p`, or `S is Open`) has to hold for each instance of `S` that the test checks. If it reads several specs, it has to hold for each combination of their instances. This is because a proof covers every value of the parameters. An instance that the test checks with `check S in M` (5.1b) counts too. Its variables know only what the machines of `M` send, but the property still speaks of all machines and messages. In a proof, `S` sees what all machines send, so a proved invariant can be false for such an instance. `p verify` warns about each such invariant (V0104), and a violation names `M`. If the test does not check `S`, the property is not checked in that test, and another test of the command has to do it (6.6).
- **6.3** `sent e`: sent with `send`, not `announce`. `received e`: its target took it. `inflight e`: a copy waits in a buffer. A message that `halt` discards, or that was sent to a halted machine, was sent and is neither of the others. `unsent e`, for proofs only: a handler has sent or announced `e`, but it has not left yet, so no spec has seen it and nobody can take it. `sent e` and `inflight e` are already true for such a message. Between handlers (6.1) nothing is `unsent`.
  - `e targets m`: `e` was sent to `m`. `e sentBy m`: the code that sent `e` ran in `m`. Both stay true when the message is gone, and when `m` has halted.
  - `a before b`: `a` was sent before `b`. This is the order of the `send` statements in the run, not the order in which anybody took the messages.
- **6.3a `forall (e: E)` and `exists (e: E)`** in a property range over the messages sent so far (`sent e`), not over every message that could exist. The same holds for `(e: event)`. If the property already limits `e` with `sent`, `inflight`, `received` or `unsent`, only that limit applies. If it asks about `unsent e` in any other way, `e` also ranges over the announcements that wait: they are `unsent` but never `sent`. In a loop invariant, `forall new (e: E)` ranges over what the loop has sent.
- **6.3b `x is N`** goes by the type of `x`. For a machine or spec, `N` is one of its states. For a value of type `machine`, `N` is a type of machine, because machines of different types can have states with the same name. For a message, `N` is an event. Anything else is an error (E0451).
- **6.3c `init e;` and `axiom name: e;`** say what a proof may take for granted. `init` is about the moment when the setup ends (2.1a). `axiom` is about constants and `pure` functions only: it cannot read a field or a state of a machine or spec, ask which machines exist, or ask about messages, also not in a `pure` function that it calls (E0455). Such a fact can change, and an axiom holds forever. A proof uses both, and 6.6 says how `p check` tests them.
- **6.4 A handler may be treated as one step** when proving facts about machine states, `sent`, `inflight`, `received` and whether any error can occur. **Tested** for `bag` and `perSender`. It needs:
  - no `on idle` or `case idle`;
  - no `assume` after a visible operation;
  - every handler terminates;
  - results are compared up to machine names and message positions.

  Two more limits:
  - It is false for `queue` taken alone. A proof for `bag` still covers `queue`, by 3.4.
  - It says that *some* error can occur, not which one. One handler's proof means nothing until all handlers are proved.
- **6.5 It is not enough** for facts that use a spec's variables or `before`. Those need the outbox (section 11).
- **6.5a A property holds only if it has a value and that value is true.** `m.votes[3] == m.votes[3]` is false in a state where the key 3 is missing, for `p check` and in a proof. **[D]** So an invariant has to say when a key is there: `k in m.votes ==> m.votes[k] > 0`. What needs a value follows 10.1 and 10.6: the right side of `&&`, `||` and `==>` only if it is evaluated, the body of a quantifier and of a query for every element, also under `exists`, and every argument of a function. The same holds for what a proof takes as given. `init forall (s: Server) :: s.log[0] == 1;` leaves only the starts in which `log` has an element, and `axiom w[1] > 0;` says that `w` has the key 1. An axiom that has no value for some case, such as `forall (k: int) :: w[k] > 0`, is false, and from a false axiom everything follows.
- **6.6 `p check --invariants`** evaluates each `invariant` in the states that 6.1 names, and each `axiom` and `init` once in every run, when the setup ends (2.1a). The machines that the setup created have not run their entry code yet, and nothing has been sent. If an axiom or a condition is false, the test describes a system that the proof does not cover. For an axiom, the reason is usually a definition (10.19). In an axiom, `forall (n: N)` covers the machines of the test.
  - An invariant that has no value, because of an error of 10.5, a pure function that never ends, or a name that this run did not define (10.19), counts as false. One that uses a name that neither the test nor its driver defines is not checked in that test. If the body of a quantifier fails for one value, so does the whole (10.6). `P ==> Q` does not evaluate `Q` if `P` is false.
  - A variable of another type than a machine or a message needs a limit in the condition: `k in m.log`, `0 <= i && i < n`, `x == e`, or a pure function or an `exists` that says so. With `if (c) a else b`, both sides need one: it means `(c && a) || (!c && b)`. Values of `bool` and `enum` types and sets of machines are listed, sets only for up to 12 machines.
  - What an invariant asks about the past (taken and lost messages, the order of `send`) is part of the state in an exhaustive search. Only what it can tell apart is kept.
  - Partial-order reduction is off, because it skips states. `--scalarset` stays on unless an invariant depends on the order of machines, as in `keys(m)[0]`.
  - A random run has few states between handlers. After each segment, the checker finishes the other paused handlers on a copy of the state and evaluates there. If this finds a bug, the trace has these steps too. An invariant that takes long is left out in some states of a long random run, and the report says in how many.
  - An invariant that could not be evaluated, or never was, is `not checked`. The check is then no pass. There is one exception: if a test cannot evaluate it because the test does not check a spec that it reads, it is enough that another test of the same command evaluated it. The report names that test. A test that could evaluate it but left it out for another reason, such as a limit, is still no pass, whatever the other tests did.
- **6.7 `reachable name: e;`** says that some state in which invariants are evaluated satisfies `e`. It shows that a model does something, which no invariant can. A state in which `e` has no value does not satisfy it. If `e` reads a spec that the test checks several times, one instance is enough, or one combination if it reads several specs.
  - `p check --invariants` looks for such a state. One test of the command has to get there, not each. If none does, the check fails. A test that does not check a spec that `e` reads leaves it to the others, as in 6.6.
  - An exhaustive search that finishes has seen every state, so the test cannot get there. Random testing has not, so more schedules may. If a search stops at a limit, the result stays open. The report says which of these it is.
  - A proof says nothing about it, and `p verify` reports that.
  - A `reachable` can also stand inside a `test`. Then this test has to get there, every variant of it, and no other test can do it instead. It can use the parameters of the test, and `p check` looks for it without an option. Two tests can use the same name. `p verify` has nothing to say about it.
- **6.8 `expect violation X;`** in a `test` says that the test breaks `X`, an invariant or a spec that it checks. The check passes when it finds that, and fails if it does not. This shows that the model needs a rule that the test leaves out, or that `X` can fail at all.
  - What counts for a spec is an `assert` in it that is false, or the spec being hot at the end or for ever (8.5, 9.2). For an invariant it is a state in which it is false. Another error in the code of `X`, such as a missing map key, is a mistake in `X` and does not count.
  - The test looks for nothing else. Any other bug ends its run, but not the search, and the report lists the first few. Other invariants, axioms and `init` conditions are not evaluated, even with `--invariants`, because such a test often breaks an axiom on purpose. So what the test sees does not count for them either.
  - Every variant of a test with parameters has to find it. An exhaustive search that ends without it has shown that there is none. Random testing has not, and a search that stopped at a limit is `INCOMPLETE`.
  - A test has at most one, and then no `reachable`. `--mutation` leaves such a test out.

## 7. Faults

There are none in the language. **[D]** Buffers never lose or duplicate a message, and a machine stops only by `halt`. A model that needs crashes, restarts, loss or duplicates writes them with ordinary states, events and `$`.

## 8. Fairness and liveness

- **8.1 When a step counts as available.** For taking messages, `on idle`, `case idle` and `fair action`, look only at moments when the machine is ready or waiting, and only if there are infinitely many. Finishing a segment and entry code are judged at every moment. Otherwise a machine that pauses in a handler would switch off its own actions for an instant, and a `fair action` might never have to fire.
- **8.2 Weak fairness:** a step that is available at almost all of those moments is eventually taken. **Strong fairness:** a step that is available infinitely often is eventually taken.
- **8.3 Weak:** finishing a segment, entry code, `on idle`, `case idle`, and each `fair action` counted separately. **Strong:** taking each message, counted one by one and not per kind of event, unless a property names something weaker. **[D]** **None:** plain actions. The exhaustive search checks this for all three buffer kinds: with `queue` it follows from weak fairness of the machine, and for the other two it looks at each message. **Tested** against the definition on random state graphs.
- **8.4** `$` and `choose` promise nothing: the same result may come up forever. `$$` is a coin: each toss is independent of everything before it. A liveness property must hold with probability 1, whatever the scheduler does. It would not be enough to say that each result comes up infinitely often. Then a run in which `$$` loses every message to one server and none to the other would count, although the coin never does that.
- **8.5 A liveness bug** is a fair infinite run in which a spec is hot infinitely often and cold only finitely often, or a run that ends with a hot spec. **[P3]** Random testing may report the first kind only under a fair scheduler. By default `p check` takes `random`, `pos` and `pct:3` in turn, one per schedule; only the `random` schedules are fair, so only they report it.
- **8.6 A spec that is never hot** never waited for anything, so a check in which that happens says nothing about liveness. `p check` counts how often each spec with `hot` states goes into one from a state that is not hot, or starts in one. Random testing counts this in all runs together, and an exhaustive search in all steps that it tries. If a spec does so in no test of the command, the verdict is `NOT REACHED`, as for a `reachable` (6.7): this is no pass.

## 9. End of a run

- **9.1** When no *required* step is possible, the run may end here. A checker judges every such point, and also continues with the steps that are not required. Required: finishing a segment, entry code, taking a message, `on idle`, `case idle`, and `fair action`. Not required: plain actions.
- **9.2** At the end, a machine waiting in `receive` is a deadlock, and a hot spec is a liveness bug. Deferred messages and ready machines are fine. **[P3]**
- **9.3 So** a machine that waits in `receive` for something only a plain action sends is reported as a deadlock. **[D]** The report names what the machine waits for and the step that could have helped.
- **9.4** A checker that stops at a limit has not finished. That is a separate result, never PASS.

## 10. Values

- **10.1 Evaluation is strictly left to right, and each expression is evaluated once.** For `a[i] = e`: `i`, then `e`, then the write. For `x += e`: read `x`, then `e`, then the write. A method evaluates its receiver once. `&&`, `||`, `==>` and `if (c) a else b` skip what they do not need. `m.get(k, d)` always evaluates `d`. The message of an `assert` is evaluated only if the assertion fails.
- **10.2 Values are copied** by assignment, calls, sends and `for`. A `for` loop runs over the collection as it was when the loop began, and `for (i in lo ..< hi)` evaluates `lo` and `hi` once. The body cannot assign the loop's variables. `if (var l = opt)` binds a read-only copy.
- **10.3 Sets and maps iterate in one order, fixed by their values:** numbers by size, strings by content, `false` before `true`, enums by value, `none` before `some`, tuples field by field, sequences and other collections element by element, machines by name. Values of different types inside `any` go by type first. The order never depends on when something was inserted or created.
- **10.4 Integers** are 64 bits and wrap. Division rounds toward zero; dividing by zero is an error. Lean uses unbounded integers, and its report says so.
- **10.5 Errors:** an index out of range (read or write), a missing map key, a wrong cast from `any`, and an event whose payload does not have the declared type. The last one is checked when the event is held in a variable. Also errors: `insertNew` on an existing key, two equal keys in a map literal, `value()` of `none`, and `first`, `last`, `popFront`, `popBack`, `min`, `max` or `choose` on something empty, and a `slice` outside of the sequence. All of these are errors in an invariant, too: `p check` reports them. The compiler does not accept `value()`, `min()` and `max()` of a collection there. A proof asks for the same (6.5a).
- **10.5a `choose(n)`** on an integer is one of 0, 1, ..., `n`, so it has `n + 1` possible results and `choose(0)` is 0. A negative `n`, or one above 10,000, is an error. P 3 left out `n`. `choose` on a collection is one of its elements, or one of the keys of a map.
- **10.6 Collection queries.** `forall (x in s) :: c` and `exists (x in s) :: c` say whether `c` is true for every or for some element of `s`. `{e for x in s if c}` is the set of the values of `e` for the elements for which `c` is true, and `[e for x in s if c]` is the sequence of these values. The `if` part can be left out. Without elements, `forall` is true, `exists` is false and a collection is empty.
  - Like `for`, a query goes through a sequence, a set, the keys of a map, the keys and values of a map (`k, v in m`) or a range (`i in lo ..< hi`). Several parts, as in `forall (x in s, y in t) :: c`, mean one query inside the other, so `t` can use `x`. A sequence is only built from a sequence or a range, because the elements of a set have no order (10.3 fixes one, but a model should not depend on it). Maps are not built this way.
  - What a query goes through is evaluated once, before the elements. `c` and `e` then only read: they have no choice, no side effect and no call of a foreign function, also not in the functions that they call (E0315).
  - `c` is evaluated for every element, also when the result is known earlier. `e` is evaluated for the elements for which `c` is true. If one of these evaluations fails, the query is an error, whatever the order.
  - A variable of a query is only visible in the query, and cannot have a name that is already visible there.
- **10.7 Named tuples** keep their field names inside `any`.
- **10.8 A declaration** `var x = e;` runs each time it is reached, so in a loop `x` starts anew in each round. `x` ends with its block. The value of a field is a constant, and the field has it before any code of the machine runs.
- **10.9 A constant** `const N = 3;` stands for its value wherever its name is used. The compiler computes it, so there it reports an integer that does not fit, instead of wrapping. Constants can use each other in any order, but not in a circle.
- **10.10 `switch (e) { case a, b { ... } default { ... } }`** evaluates `e` once and runs the block of the case with an equal value, or else the `default`. Exactly one block runs. The values are constants, and no two are equal. Without a `default`, the cases must name every value of an enum, or both booleans. `break` and `continue` act on the loop around the `switch`.
- **10.11 Names of enum values.** Several enums can have a value with the same name. A name alone means the value of the enum that its place asks for. If no place says which one, it is an error, and `Color.RED` is the way to write it.
- **10.12 `if (c) a else b`** evaluates `c` and then exactly one of the two values. Only that one can fail, make a choice or have a side effect. The `else` part is always there and goes as far as it can: `if (c) 1 else 2 + 3` ends with `2 + 3`.
- **10.13 `r with (f = a, g = b)`** evaluates the named tuple `r`, then `a`, then `b`, and gives a copy of `r` with the new values of `f` and `g`. `r` itself does not change. It binds like `.`, so `r with (f = a).f` is `a`.
- **10.14 Text.** `f"x is {x}"` evaluates its values from left to right and is a string. `{{` and `}}` stand for one brace. An f-string ends on the line where it starts. Values look like this in the text: numbers in decimal, and a `float` without a fraction as a whole number; `true` and `false`; the characters of a string without quotes, also inside a collection; events and enum values by name, without the name of the enum; machines as `machine(3)`; `null`, also for `none`; and collections and tuples as `[1, 2]`, `{1, 2}`, `{1: a, 2: b}`, `(1, a)` and `(x = 1, y = a)`, in the order of 10.3. Two different values can have the same text, so compare the values and not their text.
- **10.15 `option[T]`** is `none` or holds one value of type `T`, which cannot be an option, `any` or `data`. Where the place asks for an `option[T]`, a value of type `T` becomes an option that holds it: in an assignment, an argument, a payload, a `return`, an element that is written out, on either side of `==`, `!=` and `in`, and as `a` or `b` of `if (c) a else b` if the other one is an option. This is for the value itself only, so a `seq[T]` is not a `seq[option[T]]`. An option does not become an `any`. Two options are equal if both are `none` or both hold equal values.
- **10.15a Reading an option.** `o.value()` is the value inside. `o.getOr(d)` evaluates `o` and then always `d`, and is `d` only if `o` is `none`. `m.get(k)` is `none` if the key `k` is missing. `if (var x = o) a else b` evaluates `o` once. If it holds a value, `a` runs, and `x` is a copy of the value that cannot be assigned. Otherwise `b` runs, where `x` is not visible.
- **10.15b** Until `null` is gone, an option that would hold a machine or an event that is `null` is `none`.
- **10.16 Joining and cutting sequences.** `s + t` is a new sequence with the elements of `s` and then those of `t`. `s.slice(i, j)` has the elements from place `i` up to, but not including, place `j`. It is an error unless `0 <= i <= j <= s.size()`. `s.indexOf(x)` is the first place of `x`, or `none` if `x` is not in `s`.
- **10.17 Sets.** `a.union(b)`, `a.intersect(b)` and `a.difference(b)` are new sets with the elements that are in one of the two, in both, and in `a` but not in `b`. `a.isSubsetOf(b)` says whether every element of `a` is in `b`. The two sets have the same type.
- **10.18 Numbers.** For a sequence or set `c` of `int` or `float`, `c.sum()` adds the elements in their order, starting from 0. `c.min()` and `c.max()` also work on strings, and an empty `c` is an error. `min(a, b, ..)` and `max(a, b, ..)` take two or more values of one of these three types, and `abs(x)` takes a number. All arguments are evaluated, from left to right. If two values are equal, the result is the first one. That shows only for `0.0` and `-0.0`. The sum and `abs` wrap like other operations on integers. A function that the model declares with one of these names takes the place of the built-in one.
- **10.19 What a model leaves open.** `pure f(x: T): R;` is a function without a body and `const c: T;` a constant without a value. In a proof they can be anything that the axioms allow. Each run needs one meaning for them, and the test gives it: `define f(x) = e;` or `define c = e;`, in the test or in the code of its driver. **[D]**
  - A definition in a test can use constants, the parameters of the test, `pure` functions and other definitions. One in the driver can also use its variables, fields and parameters and `this`. It takes their values when the `define` runs, so a later change does not matter.
  - A definition only reads. It makes no choice, creates nothing, and calls only `pure` functions. It cannot read the fields of a machine or say `sent e`, because in a proof the meaning is the same in every state.
  - The driver defines a name during the setup (2.1a). It is an error to define a name later, twice, or in another machine, and to use one before it is defined. The specs start before the driver, so what they use there is defined in the test. An `if` around a `define` is allowed: then a run can go wrong because it did not define a name that it uses.
  - The compiler reports a name that a machine of the test, a spec that it checks, an argument or another definition uses, and that neither the test nor its driver defines. It does not follow which branch runs.
  - Only what the model leaves open can be defined, because a proof uses the body or value that is there.
- **10.20 A value before the first read.** A machine, an event, `any`, `data`, a foreign type and a tuple with one of them inside have no default value. **[D]** Until `null` is gone, a variable of such a type starts with `null`, and `p check` warns about it (L0104) if some way through the code reads the variable before it has a value. For a local variable, every way through its function counts. For a field, every way through the machine counts: entry, exit and handler code, `goto`, `raise`, actions, `receive`, and the functions that they call. A loop may run no round, and a condition may be true or false whatever it says. An event that no machine sends can only be raised. A variable that the model compares with `null` gets no warning; it becomes an option.
- **10.21 Types of machines.** A variable of type `Server` holds machines that `new Server(..)` created (2.7a says what `replace` does), even if another machine takes the same events. **[D]** Every machine fits into the type `machine`. A list with machines of several types, such as `[server, client]`, holds values of type `machine`, and so does `if (c) server else client`. Any two machines can be compared, also with an option that may hold one. `m as Server` gives a value of type `machine` the type `Server`; the model has to be right about it, because no engine tests it yet.

## 11. Lean

**What the emitter does today.** A module with specs uses PLean's outbox (`PLean.Semantics.Outbox`), so the proof covers every order that specs can see:

- Each spec is `ghost` state. `observe e { … }` holds its assertions and what it does to that state.
- A handler still runs in one step. What it sent, announced and created then waits in the machine's outbox, in order. An `emit` step releases one observed event, runs the specs that observe it, and releases the unobserved entries that follow. If nothing came before the first observed event, it leaves with the handler. That these shortcuts hide no order is argued, not proved.
- Every invariant is proved to hold also while events wait. An invariant that is true only between handlers has to say so, with `unsent e` (6.3). The report claims an invariant that reads a spec only for the times that 6.1 names.
- Without specs, nothing changes: the handler is one step, as 6.4 allows.
- Not covered, and reported so: specs with loops, `announce` in a loop, sends of events held in variables, and spec assertions that quantify over machines or messages.
- A proof starts without messages. So an event that no machine sends never occurs in it, and neither does what follows from that event. The report names the handled events that can never occur. To cover them, add a machine that sends the first message.
- A proof starts with any number of machines, each in its start state, with the default value in its fields. A field that an `init` mentions can start with any value that the condition allows. A parameter can start with any value of its type, because the proof does not know who created the machine: state what you need about it in an `init`.
- A spec's parameters are constants without a known value, `S.p` in an invariant. The proof covers every value that the `init` declarations allow, whatever arguments a test gives. Repeat in an invariant what a step needs to know about them. A `check` line has no meaning in a proof.
- A `define` (10.19) has no meaning in a proof either. The proof holds for every function and constant that the axioms allow. It does not show that a driver defines a name before something uses it.
- Not covered, and reported so: a machine with parameters that is created in a loop.
- A term in Lean always has a value. So an invariant, an axiom, an `init`, the invariant of a loop and a contract say in Lean also that they can be evaluated (6.5a): `m[k] > 0` becomes `k ∈ m ∧ m[k] > 0`, unless the formula around it says `k in m` already. And in a handler or a spec, whatever can be an error in P (10.5) becomes an assertion in front of the statement. For a query, it says that no element fails. For a call of a `pure` function, it says that the body does not fail for these arguments. This is not possible for a function that can fail and calls itself, and it is reported.
- Not covered, and reported so: a collection of sets or maps that is written out or built, such as `{ {1, 2}, s }`. PLean compares the inner sets by the order in which they were filled, so `{ {1, 2}, {2, 1} }` would have two elements. Also not covered: a query with something that can fail inside the condition of a loop.
- Not possible to say in an invariant: which machine sent an event. If two events of one handler wait and a spec needs them in order, the proof may need that.

The outbox below is the full plan. `assume` is not in PLean yet.

PLean must reach the same states, errors and spec event orders as sections 2 to 7.

- **A handler fills an ordered outbox.** Its entries are sends, announcements, new machines, `halt`, every `assume`, and every assertion or ghost update that reads a spec's state or other shared state.
- **An `emit` step** performs the next entry. For a send, it runs the specs and then puts the message in the network.
- **Until its outbox is empty,** a machine starts no handler, resumes no `receive`, and runs no entry code or action.
- **Tested:** the outbox gives the same machine states, errors and spec orders as section 2 on 107 random programs. Treating the handler as one step gives the wrong spec order in 17 of them. Those programs had no `assume`.

## 12. Refinement and composition

- **12.0 Refinement:** every visible trace of the implementation, limited to the abstraction's events and machines, is a trace of the abstraction. A message is hidden only if both ends are inside the component.
- **12.1** A visible trace lists visible sends, announcements and creations, in the order of 2.3, with the event, payload and target. A creation is listed with its constructor argument. For a `perSender` target it also has the sender.
- **12.2** For comparison, a machine is named by its interface and its number among the visible creations of that interface. The name of section 1 would reveal a hidden creator.
- **12.3** Both systems must try the switches of section 2 at every visible operation, or a system may fail to refine itself.
- **12.4** Results for components carry over to the whole for `bag`, and for `perSender` if the sender is compared, when no machine has `on idle` or `case idle`. **Tested** on small systems. They are **not** claimed for `queue` **[D]**, because 2.4 lets messages arrive in another order than the visible one.

## 13. Emitted Rust

A handler returns all its effects at once, in order. The host delivers the messages. `BUFFER` of each generated machine says which order the model declares, and the host must keep at least that order. For a machine with actions, `enabled_actions` lists those that are possible now, and `act` starts one. The host decides when. It must start each `fair action` that stays possible, sooner or later. A service that must survive a crash stores the machine's state, its still-deferred messages and the effects not yet released together, before it releases any effect. After a restart it releases the rest. If a handler fails, it returns the effects so far along with the error.

The host gives out the ids of new machines. Code that generated Rust cannot run is refused when it is exported: `$`, `choose` and `receive`, among others. Entry code that can lead back to its own state (2.5b) runs all its rounds in one call, so a loop that never ends never returns. `p export --rust` warns about such code. Functions without a body and constants without a value are refused too, because only tests define them.

## 14. Monitoring a log

The project owner has not confirmed this section yet, and `FORMAL_SEMANTICS.md` does not cover it. It says what `p observe` claims about the log of a running system.

- **14.1 What a log says.** Timestamps order the events. Where they are equal or missing, the `seq` numbers order the events of one host, or else the order of its lines does. For events of different hosts, the order is then open. A log stands for every order of its events that fits.
- **14.2 Verdicts.** One instance of a spec sees the whole log, as in a model. The log **passes** if it is complete for the events that the spec observes and the spec holds in every such order. It is a **violation** if the spec fails in every such order, whatever may be missing. Otherwise it is **inconclusive**. So is a log that ends with a hot spec, because what the spec waits for may come later, and a log without any event that a spec observes.
- **14.3 The tool is stricter than 14.2.** It does not try the orders. If it cannot tell the order of two neighbouring observed events, it says `inconclusive`, even if the spec gives the same result either way. It also says so if there is any line that it does not understand, because it cannot know what that line hides. Only a violation before those places still counts.
- **14.3a Specs with parameters** get their arguments from a test: `p observe -tc <test>` runs the specs that this test checks. They also use what the test defines (10.19). The rest of the test plays no role, so a spec that needs a definition of the driver is refused, and an `expect violation` (6.8) does not turn a violation in the log into a pass.
- **14.4 Timestamps of different hosts are trusted.** If their clocks differ, the tool may see the events in a wrong order, and then a pass or a violation can be wrong.
- **14.5 Keys.** The key of an event, such as an account or a lock, says that the event does not concern events with other keys. The tool checks this: it also runs one instance of each spec per key, and if the results differ, it says `inconclusive`. `--per-key` states that every spec is meant to have one instance per key. The tool then leaves out the run over the whole log, so a violation that takes events of two keys does not show.

**Example.** A spec says that a lock has at most one holder. Host A logs that client 1 gets the lock at time 10 and releases it at time 20. Host B logs that client 2 gets it.

| Time on host B | Orders that fit | Verdict |
|---|---|---|
| 25 | get, release, get | pass |
| 15 | get, get, release | violation |
| 20 | both of these | inconclusive |

## Not settled

- How a Lean proof talks about messages still in an outbox.
- Fairness was tested on one small family of programs only.
- `assume` in a spec. `FORMAL_SEMANTICS.md` (A2) has none, but the compiler accepts it. There the checker discards the run, and `p observe` skips the `assume`.
- Section 12 was tested by simulation on a few hand-written systems. The ModP proofs would have to be redone for these rules.
