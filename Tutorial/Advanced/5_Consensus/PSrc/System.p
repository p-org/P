event eRequestVote: (src: Node);
event eVote: (voter: Node);

pure nodes(): set[machine];
pure isQuorum(s: set[machine]): bool;

init-condition forall (m: machine) :: m in nodes() == m is Node;
axiom forall (q1: set[machine], q2: set[machine]) :: 
    isQuorum(q1) && isQuorum(q2) ==> exists (a: machine) :: a in q1 && a in q2;
axiom forall (q: set[machine]) :: 
    isQuorum(q) ==> forall (a: machine) :: a in q ==> a in nodes();

init-condition forall (n: Node) :: !n.voted && n.votes == default(set[machine]);

machine Node {
    var voted: bool;
    var votes: set[machine];
    // Whom this node voted for. Only the proof uses it.
    ghost var votedFor: machine;

    start state RequestVoting {
        entry {
            var m: machine;
            foreach (m in nodes())
                invariant forall new (e: event) :: e is eRequestVote;
                invariant forall new (e: eRequestVote) :: e.src == this;
            {
                send m, eRequestVote, (src=this,);
            }
        }

        on eRequestVote do (payload: (src: Node)) {
            if (!voted) {
                voted = true;
                votedFor = payload.src;
                send payload.src, eVote, (voter=this,);
            }
        }

        on eVote do (payload: (voter: Node)) {
            votes += (payload.voter);
            if (isQuorum(votes)) {
                goto Won;
            }
        }

    }

    state Won {
        ignore eRequestVote, eVote;
    }
}

Lemma config {
    invariant node_set: forall (m: machine) :: m in nodes() == m is Node;
}

Lemma routing {
    invariant request_target: forall (e: eRequestVote, m: machine) :: e targets m ==> m is Node;
    invariant request_from: forall (e: eRequestVote) :: e.src is Node;
    invariant vote_target: forall (e: eVote, m: machine) :: e targets m ==> m is Node;
    invariant vote_from: forall (e: eVote) :: e.voter is Node;
}

Lemma quorum_votes {
    invariant vote_is_recorded: forall (e: eVote, m: machine) :: e targets m ==>
        e.voter.voted && e.voter.votedFor == m;
    invariant counted_is_recorded: forall (n: Node, v: Node) :: v in n.votes ==>
        v.voted && v.votedFor == n;
    invariant counted_is_node: forall (n: Node, v: machine) :: v in n.votes ==> v is Node;
    invariant won_implies_quorum_votes:
        forall (n: Node) :: n is Won ==> isQuorum(n.votes);
}

Theorem election_safety {
    invariant unique_leader:
        forall (n1: Node, n2: Node) :: n1 is Won && n2 is Won ==> n1 == n2;
}
Proof {
    prove config;
    prove routing using config;
    prove quorum_votes using routing;
    prove election_safety using routing, quorum_votes;
    prove default using config, routing;
}
