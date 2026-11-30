/-
EPaxos*: the corrected Egalitarian Paxos of Ryabinin, Gotsman and Sutra (OPODIS 2025), and
proofs of its Agreement and Visibility properties (the paper's Invariants 1 and 2).

- `Examples/EPaxos/Model.lean`: the protocol, its invariants, and an outline of the proof;
- `Examples/EPaxos/Basics.lean`, `Examples/EPaxos/Agreement.lean`,
  `Examples/EPaxos/Visibility.lean`: the lemmas proved by hand;
- `Examples/EPaxos/Witness.lean`: the tactics that finish the goals whose solver proofs crush
  cannot replay (that a message was sent, mostly);
- `Examples/EPaxos/Steps/`: the obligations that are stated by hand, one file per lemma.

`#pverify` proves the remaining obligations and assembles `EPaxos.safe`,
`EPaxos.safety_holds` and `EPaxos.visible_holds`.
-/
import Examples.EPaxos.Steps.Preaccepts
import Examples.EPaxos.Steps.Validations
import Examples.EPaxos.Steps.Inits
import Examples.EPaxos.Steps.Prereplies
import Examples.EPaxos.Steps.Candidates
import Examples.EPaxos.Steps.Values
import Examples.EPaxos.Steps.Payloads
import Examples.EPaxos.Steps.Kept
import Examples.EPaxos.Steps.Voters
import Examples.EPaxos.Steps.Witnesses
import Examples.EPaxos.Steps.Witnesses_2
import Examples.EPaxos.Steps.Witnesses_3
import Examples.EPaxos.Steps.Witnesses_4
import Examples.EPaxos.Steps.Witnesses_5
import Examples.EPaxos.Steps.Ordering
import Examples.EPaxos.Steps.Phase1
import Examples.EPaxos.Steps.Phase1_2
import Examples.EPaxos.Steps.Votes
import Examples.EPaxos.Steps.Votes_2
import Examples.EPaxos.Steps.Accepted
import Examples.EPaxos.Steps.Accepted_2
import Examples.EPaxos.Steps.Promises
import Examples.EPaxos.Steps.Repliers
import Examples.EPaxos.Steps.Recovery
import Examples.EPaxos.Steps.Recovery_2
import Examples.EPaxos.Steps.Recovery_3
import Examples.EPaxos.Steps.Decisions
import Examples.EPaxos.Steps.Committed
import Examples.EPaxos.Steps.Reported
import Examples.EPaxos.Steps.Evidence
import Examples.EPaxos.Steps.Outcomes
import Examples.EPaxos.Steps.Validated
import Examples.EPaxos.Steps.Belated
import Examples.EPaxos.Steps.Invalidated
import Examples.EPaxos.Steps.Waiting
import Examples.EPaxos.Steps.Entries
import Examples.EPaxos.Steps.ComEntries
import Examples.EPaxos.Steps.ComEntries_2
import Examples.EPaxos.Steps.Fastpath
import Examples.EPaxos.Steps.Safety
import Examples.EPaxos.Steps.Safety_2
import Examples.EPaxos.Steps.Handlers
import Examples.EPaxos.Steps.VAcc
import Examples.EPaxos.Steps.VVal
import Examples.EPaxos.Steps.VRc
import Examples.EPaxos.Steps.VDecided
import Examples.EPaxos.Steps.VOrder
import Examples.EPaxos.Steps.Visible

#pverify EPaxos
