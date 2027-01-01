spec SafetyLeaderCompleteness observes eBecomeLeader {
    var committedLogs: set[tServerLog];

    start state Init {
        entry {
            committedLogs = default(set[tServerLog]);
            goto MonitoringLeaderChange;
        }
    }

    state MonitoringLeaderChange {
        on eBecomeLeader do (payload: (term:int, leader:Server, log: seq[tServerLog], commitIndex: int)) {
            // check all already-committed logs is remain committed in the new leader's log
            var i: int;
            for (e in committedLogs) {
                assert e in payload.log, f"{e} was committed before but not in the new leader's log";
            }
            // add the committed logs
            i = 0;
            while (i <= payload.commitIndex) {
                committedLogs.add(payload.log[i]);
                i = i + 1;
            }
        }
    }
}