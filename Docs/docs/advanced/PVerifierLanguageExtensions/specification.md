## Specifications

# Specifications

The P verifier adds three kinds of specifications: global invariants, loop invariants, and function contracts. We cover each type in its own subsection below.

## Global Invariants

Global invariants are properties that should hold true throughout the execution of the system.

**Syntax:** `invariant [name:] expression;`

`name` is an optional name for the invariant, and `expression` is a boolean expression that should hold true in all reachable states.

??? note "Grammar"
    ```
    invariant [name:] expression;    # Global Invariant Declaration
    ```

=== "Basic Invariants"

    ``` java
    // Simple invariant that checks a coordinator property
    invariant one_coordinator: forall (m: machine) :: m == coordinator() <==> m is Coordinator;
    
    // Invariant to ensure messages are directed to the right machines
    invariant never_req_to_coordinator: forall (e: event) :: e is eVoteReq && e targets coordinator() ==> !inflight e;
    
    // Safety property invariant
    invariant safety: forall (p1: Participant) :: p1 is Accepted ==> (forall (p2: Participant) :: preference(p2));
    ```

### Invariants in tests

`p check --invariants` evaluates every invariant in each state that a test gets to and in which no handler is running. No proof is needed. A violation is a bug with a trace, and the report names the values that break the invariant. This is a quick way to find a wrong invariant before you try to prove it.

The report says how often each invariant was evaluated. One that was never evaluated is no pass: the report then says why. An invariant that reads a spec, such as `Progress.pending == 0`, can only be evaluated in the tests that check this spec. It is enough if one test of the command does.

## Reachable States

A `reachable` declaration says that the system can get to a state that satisfies a condition. An invariant cannot say this: `P ==> Q` is also true if `P` never happens.

**Syntax:** `reachable name: expression;`

`p check --invariants` looks for such a state, and fails if no test gets to one. The report says whether the search saw every state, or whether random testing only did not get there. `p verify` does not use the declaration.

Invariants, axioms, lemmas, theorems and `reachable` declarations each need a name of their own, because the reports and proofs use these names.

=== "Reachable States"

    ``` java
    // Some transaction gets committed
    reachable some_commit: exists (c: Coordinator) :: c is Committed;
    ```

## Loop Invariants

Loop invariants are properties that should hold true during the execution of loops.

**Syntax:** `invariant expression;`

`expression` is a boolean expression that should hold true throughout the execution of the loop.

??? note "Grammar"
    ```
    invariant expression;    # Loop Invariant
    ```

=== "Loop Invariants"

    ``` java
    foreach (p in participants()) 
        invariant forall new (e: event) :: forall (m: machine) :: e targets m ==> m in participants();
        invariant forall new (e: event) :: e is eVoteReq;
    {
        send p, eVoteReq;
    }
    ```

## Function Contracts

Function contracts specify preconditions, postconditions, and return value names for functions.

**Syntax:** `requires expression;` and `ensures expression;` and `return (name: type);`

`requires` specifies a precondition that must be true before the function is executed, `ensures` specifies a postcondition that must be true after the function is executed, and `return` binds the return value to name that you can write pre- and postconditions over.

`p verify` checks `requires` at every call. It does not check `ensures`: a foreign function has no body in P, so the proof trusts that its result satisfies them, and the report lists them under `axioms used`. If no result can satisfy the `ensures`, the proof is worthless, because everything follows from it.

??? note "Grammar"
    ```
    requires expression;    # Function Precondition
    ensures expression;     # Function Postcondition
    return (name: type);    # Function Return Binding
    ```

=== "Function Contracts"

    ``` java
    fun RandomParticipant(s: set[machine]) 
        return (x: machine);
        requires sizeof(s) > 0;
        ensures x in s;
    ```

## Special Predicates

P provides special predicates for specifying message state:

- `inflight e`: True if message `e` has been sent but not yet received
- `sent e`: True if message `e` has been sent (regardless of whether it has been received)

---

### Quantifiers

P supports several quantifier expressions for specifying properties over collections:

- `forall (x: type) :: expression`: True if the expression is true for all instances of the specified type
- `exists (x: type) :: expression`: True if the expression is true for at least one instance of the specified type
- `forall new (x: type) :: expression`: Similar to `forall`, but specifically quantifies over newly sent events in the body of a loop. Can only be used in loop invariants.

=== "Quantifier Examples"

    ``` java
    // Universal quantification
    invariant all_participants_ready: forall (p: Participant) :: p.status == READY;
    
    // Existential quantification
    invariant leader_exists: exists (p: Participant) :: p.isLeader;
    
    // Quantifying over new events in a loop
    foreach (p in participants()) 
        invariant forall new (e: event) :: e is eVoteReq;
    {
        send p, eVoteReq;
    }
    ```