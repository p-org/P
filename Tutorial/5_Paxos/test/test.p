test testBasicPaxos3on5 {
  system union Paxos, { BasicPaxos3on5 };
  main BasicPaxos3on5;
  check OneValueTaught;
}

test testBasicPaxos3on3 {
  system union Paxos, { BasicPaxos3on3 };
  main BasicPaxos3on3;
  check OneValueTaught;
}

test testBasicPaxos3on1 {
  system union Paxos, { BasicPaxos3on1 };
  main BasicPaxos3on1;
  check OneValueTaught;
}

test testBasicPaxos2on3 {
  system union Paxos, { BasicPaxos2on3 };
  main BasicPaxos2on3;
  check OneValueTaught;
}

test testBasicPaxos2on2 {
  system union Paxos, { BasicPaxos2on2 };
  main BasicPaxos2on2;
  check OneValueTaught;
}

test testBasicPaxos1on1 {
  system union Paxos, { BasicPaxos1on1 };
  main BasicPaxos1on1;
  check OneValueTaught;
}

type tPaxosConfig = (n_proposers: int, n_acceptors: int, n_learners: int);

event ePaxosConfig: (quorum: int);

fun SetupPaxos(cfg: tPaxosConfig) {
	var i: int;
	var proposers: set[Proposer];
	var jury: set[Acceptor];
	var school: set[Learner];
	
	var proposerCfg: tProposerConfig;

	announce ePaxosConfig, (quorum = cfg.n_acceptors / 2 + 1,);

	i = 0;
	while (i < cfg.n_acceptors) {
		i = i + 1;
		jury.add(new Acceptor());
	}
	i = 0;
	while (i < cfg.n_learners) {
		i = i + 1;
		school.add(new Learner());
	}
	i = 0;
	while (i < cfg.n_proposers) {
		i = i + 1;
		proposerCfg = (jury = jury, school = school, value_to_propose = i + 100 + choose(50), proposer_id = i + choose(50));
		proposers.add(new Proposer(jury = proposerCfg.jury, school = proposerCfg.school, start_value_to_propose = proposerCfg.value_to_propose, ballot_n = proposerCfg.proposer_id));
	}
}

machine BasicPaxos3on5 {
	start state Init {
		entry {
			var config: tPaxosConfig;
			config = (n_proposers = 3, n_acceptors = 5, n_learners = 1);
			SetupPaxos(config);
		}
	}
}

machine BasicPaxos3on3 {
	start state Init {
		entry {
			var config: tPaxosConfig;
			config = (n_proposers = 3, n_acceptors = 3, n_learners = 1);
			SetupPaxos(config);
		}
	}
}

machine BasicPaxos3on1 {
	start state Init {
		entry {
			var config: tPaxosConfig;
			config = (n_proposers = 3, n_acceptors = 1, n_learners = 1);
			SetupPaxos(config);
		}
	}
}

machine BasicPaxos2on3 {
	start state Init {
		entry {
			var config: tPaxosConfig;
			config = (n_proposers = 2, n_acceptors = 3, n_learners = 1);
			SetupPaxos(config);
		}
	}
}

machine BasicPaxos2on2 {
	start state Init {
		entry {
			var config: tPaxosConfig;
			config = (n_proposers = 2, n_acceptors = 2, n_learners = 1);
			SetupPaxos(config);
		}
	}
}

machine BasicPaxos1on1 {
	start state Init {
		entry {
			var config: tPaxosConfig;
			config = (n_proposers = 1, n_acceptors = 1, n_learners = 1);
			SetupPaxos(config);
		}
	}
}

machine BasicPaxos4on4 {
	start state Init {
		entry {
			var config: tPaxosConfig;
			config = (n_proposers = 4, n_acceptors = 4, n_learners = 1);
			SetupPaxos(config);
		}
	}
}
