P 3.0 Changes

=== PChecker cooperative scheduler (#1002) ===
- PChecker runs the state machines of a schedule cooperatively on one thread
  (it used to run each on its own controlled task). P programs need no
  changes, but some now behave differently, because values they shared by
  mistake are now copied (see "PChecker value copies" below). C# code that
  uses the checker directly, and foreign code, may have to change:
- Re-run `p compile` for every project. Generated code is stamped with
  `[assembly: GeneratedCodeVersion(...)]`, and `p check` refuses a
  `PGenerated` dll from another version of P (or one without the stamp) with
  "... was compiled by an older version of P ... Please re-run 'p compile'"
  and exit code 2, instead of reporting bogus bugs. Foreign code built
  against the P runtime must be recompiled too.
- Removed, with no replacement, because they need the removed multi-threaded
  task layer: the `PChecker.Tasks` namespace, asynchronous (`async` or
  `Task`-returning) test methods, `TestingEngine.Create(CheckerConfiguration,
  Func<Task>)`, `ControlledRuntime.SendEventAndExecuteAsync` and
  `ControlledRuntime.CreateStateMachineAndExecuteAsync`. Test methods must be
  synchronous (`public static void`, with no parameter or a
  `ControlledRuntime`). Test discovery of a harness built against the removed
  types lists them and says so.
- Also removed: `PChecker.Random.Generator` (use `RandomBoolean()` and
  `RandomInteger(n)` of the state machine passed to the foreign function) and
  `VectorTime.Clock`.
- `StateMachine.ReceiveEventAsync` returns `ValueTask<Event>` (it returned
  `Task<Event>`): await it once, or call `.AsTask()`.
- `StateMachine.SendEvent` and `StateMachine.CreateInterface` keep their
  synchronous signatures for foreign code, but no longer send or create right
  away (see "PChecker foreign sends and creates" below and
  Docs/docs/manual/foreigntypesfunctions.md). Generated code uses the new
  `SendEventAsync`/`CreateInterfaceAsync`, which are scheduling points, and
  wraps foreign calls in `BeginForeignCall()`/`EndForeignCallAsync()`;
  foreign code should not call them.
- `RaiseEvent` and `RaiseGotoStateEvent<S>()` called from foreign code no
  longer throw to unwind the foreign function: they record the transition,
  which is taken when the foreign function returns, so return right after
  calling them. `PNonStandardReturnException` and `NonStandardReturn` are
  kept as `[Obsolete]` and never thrown.
  `ControlledRuntime.SendEvent(StateMachineId, Event)` is `[Obsolete]`: use
  `StateMachine.SendEvent`. Like it, the send is now performed when the
  foreign function returns.
- `StateMachineId.Name` and `StateMachineId.Value` are now properties (they
  were fields): code compiled against them must be recompiled.
- The C# test method cannot be suspended. Only its first create (while no
  state machine is enabled yet) takes the scheduling point of a P `new`; the
  machines it creates start running after it returns, so the test method no
  longer interleaves with them.
- Traces say "... was created by the test." (text and JSON) and "test" (XML)
  for a machine created by the test method, instead of "... was created by
  task 'N'", whose number varied between runs.
- Schedules are explored without building traces. A failing schedule is
  replayed with tracing to write its `.txt` and `.trace.json`, so its foreign
  code (and the per-schedule dispose method of a C# test) runs once more. If
  the replay does not reproduce the bug (e.g. the program depends on static
  state in foreign code), the checker prints a warning and puts it at the top
  of the text trace; both traces still end with the bug found by
  exploration. A replay that runs past the end of the recorded schedule is
  reported as not reproducing the bug, never as a deadlock, even when a
  machine is blocked in a receive. `--verbose` traces every schedule as it
  runs, as before.
- With `--explore`, which writes no traces, failing schedules are neither
  traced nor replayed.
- New option `--no-activity-coverage` skips the activity coverage reports
  (`.coverage.txt` and `.sci`), which add time to every schedule explored.
  Scenario coverage is still collected (see Docs/docs/getstarted/usingP.md).
- Schedules run on a dedicated thread with a 256 MB stack, not on a thread
  pool thread (1.5 MB on macOS runs low after a few hundred levels of recursion
  in P or foreign code). Only the pages used are committed.
- Misuse of the runtime is an internal error (exit code 2), not a bug in the
  P program: a scheduling point taken from a thread other than the scheduler's
  (e.g. after .NET resumes an operation on the thread pool, which happens when
  recursion runs the stack low), and an operation scheduled while it is not
  waiting at a scheduling point. Inside a foreign call, a send from another
  thread that the foreign code waits for is deferred to the scheduler's thread,
  like a send from the same thread. Binding failures (`MissingMethodException`,
  `MissingFieldException`, `TypeLoadException`) on a member or type of the P
  runtime (namespace `PChecker`) are internal errors that say to re-run
  `p compile`; the same exceptions raised for anything else, for example by
  foreign code through reflection, are reported as bugs.
- A P function that only announces stays synchronous (`void`): foreign code
  that calls it back gets no `Task`.
- A `CustomStateMachineRuntimeLogType` logger does not observe the replay
  that traces a failing schedule; it sees the exploration only.
- XML traces name the test, not a task, as the sender of a machine's first
  event (`senderName`/`senderType` are "test", as for the creator).
- Known gaps, not fixed here:
  - The replay with tracing can number machines differently from exploration
    when foreign code creates machines and generated code prints one of them
    before its scheduling point; the replay then warns that it diverged.
  - When .NET resumes a continuation on the thread pool during deep recursion,
    that thread can keep running P or foreign code of the dead runtime until
    its next runtime call fails; the error is still reported.
  - In a hand-written C# state machine, `StateMachine.SendEvent`,
    `StateMachine.CreateInterface`, the protected
    `StateMachine.CreateStateMachine` and `ControlledRuntime.CreateStateMachine`
    called from an action (outside a foreign call) are performed only when
    the action returns. An action that sends and then awaits
    `ReceiveEventAsync` reports a deadlock; one that calls `SendEvent` and
    then awaits `SendEventAsync` delivers the second event first; and one
    that creates a machine and then awaits its reply waits on a machine that
    has not been created yet. Use `SendEventAsync`, `CreateInterfaceAsync`
    and `CreateStateMachineAsync` in C# actions.
  - Foreign code that keeps running after `RaiseEvent` or
    `RaiseGotoStateEvent<S>()` is not detected: its later sends and creates
    are performed, and a second raise is reported as a bug in the P program
    ("RaiseEvent transition ... was not processed"). On master the raise
    unwound the foreign function.
  - `ControlledRuntime.Monitor<T>` and the protected `StateMachine.Monitor<T>`
    called from foreign code are not deferred: monitors observe the event
    right away, before the sends that the foreign code requested earlier in
    the same call. Use `Announce`, which is deferred in order with the sends.
  - The version check compares a hand-bumped `Current` in
    `GeneratedCodeVersionAttribute`; nothing ties a codegen change to bumping it.

=== PChecker value copies ===
- Master shared some values between variables, elements and payloads, so
  these programs now behave differently (each now follows P's value
  semantics):
  - A function that changes a parameter passed as an element (`f(s[0])`) no
    longer changes the caller's element, and changing the result of
    `return s[0]` no longer changes `s`.
  - Changing the result of `choose(s)`, or a `foreach` item (a local or a
    field, during or after the loop), no longer changes the collection.
  - Changing a variable after using it as a map key or set element, or
    changing a key taken from a map with `choose`, no longer fails with
    `PFrozenMutationException` or a duplicate-key `ArgumentException`.
  - In `raise e, payload`, the event expression is evaluated once (master
    evaluated a function call there twice).
  - Foreign code that changes an argument in place no longer changes the
    collection element that P code passed (`F(s[0])`), nor a payload that P
    code sent earlier from the same variable.
- `send m, e, a, b`, `raise e, a, b` and `announce e, a, b`, for an event whose
  payload is a tuple, pass the payload `(a, b)`, as `goto` and `new` do.
  Master passed only `a`, and the checker then failed with an
  `InvalidCastException`.

=== PChecker runtime values used by foreign code ===
- `PTuple.fieldValues` and `PNamedTuple.fieldValues` are now
  `IReadOnlyList<IPValue>` (they were `List<IPValue>`): change a field through
  the tuple's indexer (`t[i] = v`, `t["name"] = v`). `PNamedTuple.fieldNames`
  is now a `ReadOnlyCollection<string>`, because tuples of a type share their
  field names. Tuples can no longer grow: `new PNamedTuple()` is gone, and
  `new PTuple()` now makes an empty tuple that stays empty.
- A tuple stored as a set element or map key is a frozen copy, with its
  fields frozen too: changing it through the indexer, `Update`, or a field
  value fails with `PFrozenMutationException`. Clones of it are not frozen.
- `fieldValues` is read-only through a cast as well (it used to return the
  backing array).
- The tuple constructors copy the arrays they are given, as before.
  Generated code uses `PTuple.FromOwnedValues`/`PNamedTuple.FromOwnedValues`,
  which keep the array.
- `PMachineValue.Permissions` is now a `ReadOnlyCollection<string>` (it was
  a `List<string>`), because copies of a machine reference share it.
- `PSeq`, `PSet` and `PMap` cache their hash only once frozen. One that is not
  frozen hashes its current contents, so a sequence changed through its
  indexer or inside one of its elements (on master its cached hash went stale)
  is found under its new value in sets and maps. Every change to a frozen one
  fails with `PFrozenMutationException` before it changes anything, including
  a set's `IntersectWith`, `ExceptWith` and `SymmetricExceptWith`. A set's
  `SymmetricExceptWith` and `ICollection<IPValue>.Add` store frozen copies of
  the elements they add, as `Add` does.

=== PChecker foreign sends and creates ===
- PChecker runs state machines cooperatively on one thread, and foreign code
  cannot be suspended. `StateMachine.SendEvent` and
  `StateMachine.CreateInterface` called from foreign code are therefore
  checked right away but performed when the foreign function returns to P
  code, each at the scheduling point of a P `send` or `new`, in order. The
  foreign function therefore runs as one step: no other machine runs between
  its sends and creates (on master each was a scheduling point inside the
  foreign function). State that foreign code shares between machines outside
  of P, such as a static field, is no longer changed by another machine while
  a foreign function runs, so bugs that need such an interleaving are no
  longer found, and the checker can report orders of foreign side effects
  that master could not produce. Monitors observe these
  sends (and events announced while the foreign function runs) at that time,
  with a copy of the payload taken when the foreign code sent or announced
  it, so changing the payload afterwards changes neither what monitors nor
  what the target observes.
  A machine created by foreign code can be sent to, but does not run, until
  then. Its id is numbered at the scheduling point of the create, as for a P
  `new`, unless the foreign code prints, compares or hashes it before.
- A choice made by foreign code (`StateMachine.RandomBoolean`,
  `RandomInteger`) is taken right away, before the scheduling points of the
  sends and creates it requested earlier in the same call, whereas the
  equivalent P code takes it after them. The same schedules are reachable,
  but for such foreign code a seed can explore another schedule than on
  master, and `.schedule` files recorded on master may not replay.
- P functions that call foreign functions (directly or through callees), and
  P functions that send or create, are now `async` in the generated C# code.
  Foreign code that calls them back gets a `Task`, which has already
  completed: ignore it, or read `.Result` for a function that returns a value
  (code that used the value directly must be changed). A P function called
  from foreign code must not `receive`.
- The arguments of a foreign call are evaluated before the call, as P code: a
  send or create in an argument takes its scheduling point then, and is not
  deferred until the foreign function returns.
- Calling `SendEvent`/`CreateInterface` on a machine other than the one
  passed to the foreign function (e.g. one saved by an earlier call) now stops
  the checker with an internal error (instead of reporting a bug in the P
  program), before monitors observe anything.
- `StateMachine.SendEvent` gives the deferred send an event of its own, with a
  copy of the payload. Changing the payload through the event after the call
  does not change what the target or monitors receive.
- A value that foreign code returns is copied when P code stores it, as a
  value a P function returns is. (Master did not copy it.)
- Full lowering (PEx and PObserve) changes: call arguments that read an
  element are copied; choose results, announce payloads and formatted print
  arguments are copied or inlined. The generated
  PEx and PObserve code differs from master's for the same program.
- Map keys are copies: a new key stored by a map indexer is a frozen copy, and
  so are the elements `PSet.UnionWith` adds. Foreign code that changes a key
  object after it is used as a key no longer changes the stored key.

=== Multi-Error Type Checker (#957, #963, #965, #967, #970) ===
- `p compile` now reports ALL type errors in one pass by default, sorted by
  source location, instead of aborting on the first error.
- Cascade-suppression (ErrorType/ErrorExpr sentinels +
  `TypeCheckingUtils.CheckAssignable`) prevents one root-cause error from
  generating downstream "incompatible operand" noise.
- Pass-level tolerance in `Analyzer.cs` (`TolerantStep`) so one bad
  machine/function doesn't clobber diagnostics from its siblings (#967).
- Cross-machine `<state>` lookup in `x is <state>` test expressions now
  resolves against the instance's specific machine (#963).
- New CLI flag `--strict-errors` / `-se` opts back into legacy abort-on-
  first behavior for users / CI scripts that depend on it (#970).
- Exit codes unchanged: 0 on success, 1 on any error. The change is
  user-visible only in the number of diagnostics emitted per failed
  compile.

=== First PL ===
- branch: `dev_p3.0/cleanup_targets`
- Targets have been renamed to `PChecker`, `PObserve`, and `Stately`; `PVerifier` and `PExhaustive` to be added later.
- Removed `Symbolic` and other engines around it.


