type tProposePayload = (proposer: machine, proposalNumber: int, proposedValue: int);
type tPromisePayload = (proposer: machine, highestProposalSeen: int, acceptedValue: int, acceptedProposal: int);
type tAcceptRequestPayload = (proposer: machine, proposalNumber: int, proposedValue: int);
type tAcceptedPayload = (proposalNumber: int, acceptedValue: int);
type tLearnPayload = (learnedValue: int);

event ePropose: tProposePayload;
event ePromise: tPromisePayload;
event eAcceptRequest: tAcceptRequestPayload;
event eAccepted: tAcceptedPayload;
event eLearn: tLearnPayload;
event eStartConsensus: int;