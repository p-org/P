type tBecomeLeader = (term:TermId, leader:Server, log: seq[tServerLog], commitIndex: LogIndex);
event eBecomeLeader: tBecomeLeader;

spec SafetyOneLeader observes eBecomeLeader{
    var termToLeader: map[int, Server];
    start state Init {
        entry {
            termToLeader = default(map[int, Server]);
        }
        on eBecomeLeader do (payload: (term:int, leader:Server, log: seq[tServerLog], commitIndex: int)) {
            if (payload.term in termToLeader) {
                assert termToLeader[payload.term] == payload.leader, f"At term {payload.term} there are multiple leaders: {termToLeader[payload.term]} and {payload.leader}.";
            }
            termToLeader.insertNew(payload.term, payload.leader);
        }
    }
}