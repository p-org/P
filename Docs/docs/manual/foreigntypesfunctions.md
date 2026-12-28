
!!! note "Foreign Types"
    Foreign types in P are types that are declared in P but defined or implemented in the foreign language ([foreign type](datatypes.md#foreign)).

!!! note "Foreign Functions"
    Foreign functions in P are local or global functions that are declared in P but defined or implemented in the foreign language ([foreign functions](functions.md#foreign-functions)).


!!! hint "Recommendation: Using Foreign Types and Functions"
    Programmers can consider implementing a particular type as Foreign type in P if it's a complicated data structure and implementing them using P types is either not possible or too cumbersome. For example, P does not support declaring recursive data types, and hence, implementing a linked-list or a tree like data-structure in P is hard. Hence, we recommend programmers to implement such types as foreign types.

    When modeling complex systems, many times programmers need to implement complicated logic/functions that manipulate or iterate over data-structures. Such functions can be easily implemented in foreign languages like Java and C# as compared to P. For example, sorting a list is easier in Java and C# through standard library functions and verbose in P. Also, functions that manipulate foreign types are implemented as foreign functions.

The [Two Phase Commit](../tutorial/twophasecommit.md) example had introduced the foreign function feature. We will now use a simple PriorityQueue example to go into the details of foreign interface in P.



### [PriorityQueue](https://github.com/p-org/P/tree/master/Tutorial/PriorityQueue)

The PriorityQueue [project](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PriorityQueue.pproj) presents an example where a `Client` uses a priority queue implemented as foreign types and functions.

#### P Source

The [PriorityQueue.p](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PSrc/PriorityQueue.p) file declares (1) a foreign type [`tPriorityQueue`](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PSrc/PriorityQueue.p#L2) and uses (2) [global foreign functions](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PSrc/PriorityQueue.p#L7-L22) to operate or interact with the priority queue.

!!! danger "P has Value Semantics (no Pass by Reference!!)"
    Note that P does not support pass by references, everything in P is always pass by value. Hence, the functions above must return a priority queue after adding the element into the queue (mutated queue).



#### P Test

The [Client.p](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PTst/Client.p) file presents a [`Client`](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PTst/Client.p#L5) state machine that uses the priority queue and performs operations on it by calling the foreign function. The `Client` machine also declares a [local foreign function](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PTst/Client.p#L46-L47) to add an element into the queue.

#### P Foreign Code

The implementation of the `tPriorityQueue` is available in [PriorityQueue.cs](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PForeign/PriorityQueue.cs)

!!! note ""
    If you want to pretty print the foreign type value, you can also override the ToString() function in their implementation.

The implementation of the global functions in [PriorityQueue.p](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PSrc/PriorityQueue.p) is available in [PriorityQueueFunctions.cs](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PForeign/PriorityQueueFunctions.cs).
Finally, the implementation of the local function in the Client machine is available in [ClientFunctions.cs](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PForeign/ClientFunctions.cs).

### Compiling PriorityQueue

Navigate to the [PriorityQueue](https://github.com/p-org/P/tree/master/Tutorial/PriorityQueue) folder and run the following command to compile the PriorityQueue project:

```shell
p compile
```

??? note "Expected Output"
    ```
    $ p compile

    .. Searching for a P project file *.pproj locally in the current folder
    .. Found P project file: P/Tutorial/PriorityQueue/PriorityQueue.pproj
    ----------------------------------------
    ==== Loading project file: P/Tutorial/PriorityQueue/PriorityQueue.pproj
    ....... includes p file: P/Tutorial/PriorityQueue/PSrc/PriorityQueue.p
    ....... includes p file: P/Tutorial/PriorityQueue/PTst/Client.p
    ....... includes p file: P/Tutorial/PriorityQueue/PTst/TestScripts.p
    ....... includes foreign file: P/Tutorial/PriorityQueue/PForeign/PriorityQueue.cs
    ....... includes foreign file: P/Tutorial/PriorityQueue/PForeign/PriorityQueueFunctions.cs
    ....... includes foreign file: P/Tutorial/PriorityQueue/PForeign/ClientFunctions.cs
    ----------------------------------------
    ----------------------------------------
    Parsing ...
    Type checking ...
    Code generation ...
    Generated PriorityQueue.cs.
    ----------------------------------------
    Compiling PriorityQueue...
    MSBuild version 17.3.1+2badb37d1 for .NET
    Determining projects to restore...
    Restored P/Tutorial/PriorityQueue/PGenerated/CSharp/PriorityQueue.csproj (in 392 ms).
    PriorityQueue -> P/Tutorial/PriorityQueue/PGenerated/CSharp/net8.0/PriorityQueue.dll

    Build succeeded.
    0 Warning(s)
    0 Error(s)

    Time Elapsed 00:00:04.08


    ----------------------------------------
    [PTool]: Thanks for using P!
    ```

### Checking PriorityQueue

Run the following command to run the test case [`tcCheckPriorityQueue`](https://github.com/p-org/P/blob/master/Tutorial/PriorityQueue/PTst/TestScripts.p#L2) in verbose mode:

```shell
p check -v
```

??? note "Expected Output"
    ``` xml
    $ p check -v

    .. Searching for a P compiled file locally in the current folder
    .. Found a P compiled file: P/Tutorial/PriorityQueue/PGenerated/CSharp/net8.0/PriorityQueue.dll
    .. Checking P/Tutorial/PriorityQueue/PGenerated/CSharp/net8.0/PriorityQueue.dll
    .. Test case :: tcCheckPriorityQueue
    ... Checker is using 'random' strategy (seed:1636311106).
    ..... Schedule #1
    <TestLog> Running test 'tcCheckPriorityQueue'.
    <CreateLog> Plang.CSharpRuntime._GodMachine(1) was created by the test.
    <CreateLog> PImplementation.Client(2) was created by Plang.CSharpRuntime._GodMachine(1).
    <StateLog> PImplementation.Client(2) enters state 'Init'.
    <PrintLog> Creating Priority Queue!
    <PrintLog> Adding Element in the Priority Queue!
    <PrintLog> Adding Element in the Priority Queue!
    <PrintLog> Adding Element in the Priority Queue!
    <PrintLog> Choosing element at location: 1
    <PrintLog> --------------
    <PrintLog> Hello
    <PrintLog> World
    <PrintLog> !!
    <PrintLog> 123
    <PrintLog> --------------
    ... ### Process 0 is terminating
    ... Emitting coverage reports:
    ..... Writing PCheckerOutput/BugFinding/PriorityQueue.dgml
    ..... Writing PCheckerOutput/BugFinding/PriorityQueue.coverage.txt
    ..... Writing PCheckerOutput/BugFinding/PriorityQueue.sci
    ... Checking statistics:
    ..... Found 0 bugs.
    ... Scheduling statistics:
    ..... Explored 1 schedule: 1 fair and 0 unfair.
    ..... Number of scheduling points in fair terminating schedules: 5 (min), 5 (avg), 5 (max).
    ... Elapsed 0.3070145 sec.
    . Done
    [PTool]: Thanks for using P!
    ```

### Interacting with the state machine from foreign code

A global foreign function receives the calling state machine as its last parameter (a `StateMachine`, or a `Monitor` when it is called from a spec), and a local foreign function is a method of the machine's class. Foreign C# code can use it to interact with the P runtime:

- `machine.SendEvent(target, new eEvent(payload))` sends an event, and `machine.CreateInterface<I_Machine>(machine, payload)` creates a machine and returns it as a `PMachineValue`. They must be called on the state machine that called the foreign function, while the foreign function runs; otherwise the checker stops with an internal error. Foreign code runs synchronously and cannot be suspended by the checker, so these sends and creates are checked right away but **performed when the foreign function returns** to P code: each of them then takes the same scheduling point as a P `send` or `new` (in the order they were requested). The foreign function itself runs as one step: no other machine runs while it runs, not even between its sends and creates. If foreign code shares state between machines outside of P (for example a static field), no other machine can change that state in the middle of a foreign function, and the checker does not explore such interleavings (older versions of P took a scheduling point at each send inside the foreign function). A nondeterministic choice that the foreign code makes (`machine.RandomBoolean()`, `machine.RandomInteger(n)`) is needed right away, so it is taken before the scheduling points of the sends and creates that the foreign code requested earlier. The same schedules are reachable, but a given seed (or a `.schedule` file recorded by an older version of P) can lead to another schedule than for the equivalent P code. Until then, a created machine can only be passed around or sent to, and its id is given its number only at its scheduling point, as for `new` (if the foreign code prints, compares or hashes the reference before that, the number is given then). Monitors do not observe the sent events yet (events announced by the foreign code with `machine.Announce`, or by P functions it calls back, are delivered to monitors at the same time, in order with the sends). `Monitor<T>(e)` is not deferred: monitors observe it right away, before the sends requested earlier in the same call, so use `machine.Announce` instead. The payload of each sent or announced event is copied when the foreign code sends or announces it, so changing it afterwards does not change what monitors and the target observe.
- A value that a foreign function returns is copied when P code stores it, as a value that a P function returns is.
- Foreign code can call back into P functions. A P function that sends, creates or calls a foreign function (directly or through callees) is `async` in the generated C# code (it returns a `Task` or `Task<T>`), but while foreign code runs its sends and creates are deferred in the same way, so the task it returns has already completed: foreign code can ignore it, or get the result of a function that returns a value with `.Result`. A P function called from foreign code must not `receive`: the checker stops with an internal error. Prefer `SendEvent`/`CreateInterface` over `SendEventAsync`/`CreateInterfaceAsync`, which are meant for generated code. A local foreign function must not call the protected `CreateStateMachineAsync`: its scheduling point is not deferred, and foreign code cannot await it, so the checker stops with an internal error.
- `machine.RaiseEvent(new eEvent())` and, in a local foreign function (where the machine's states are visible), `RaiseGotoStateEvent<S>()` raise an event or go to a state, like `raise` and `goto` in P: when the foreign function returns, the P code that called it stops and the transition is taken. The foreign function itself keeps running until it returns, so return right after raising (or check `machine.HasPendingTransition`): sends and creates it requests after raising are still performed, and raising a second time is reported as a bug.

Hope you exploit the P Foreign interface to implement and check complex systems. If you have any questions, please feel free to post them in the discussions or issues.
