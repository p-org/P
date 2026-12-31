type tKey = int;
type tValue = int;

type tTransfer = (source: Node, key: tKey, value: tValue);
type tReshard = (reshard_key: tKey, reshard_to: Node);

event eTransfer: tTransfer;
event eReshard: tReshard;

pure owns(n: Node, k: tKey): bool = k in n.kv;

machine Node {
    var kv: map[tKey, tValue];

    start state Serving {
        on eReshard do (e: tReshard) {
            var v: tValue;
            if (e.reshard_key in kv) {
                v = kv[e.reshard_key];
                kv -= (e.reshard_key);
                send e.reshard_to, eTransfer, (source=this, key=e.reshard_key, value=v);
            }
        }

        on eTransfer do (e: tTransfer) {
            kv[e.key] = e.value;
        }
    }
}

// Asks the node 'owner' to move a key to the node 'next'. Any number of these exist, each with
// values of its own, so the proof covers any sequence of requests.
machine Client {
    var owner: Node;
    var next: Node;
    var shard: tKey;

    start state Ask {
        entry {
            send owner, eReshard, (reshard_key=shard, reshard_to=next);
        }
    }
}

init-condition forall (c: Client) :: c.owner is Node && c.next is Node;
// The keys can be spread over the nodes in any way at the start.
init-condition forall (k: tKey, n1: Node, n2: Node) :: owns(n1, k) && owns(n2, k) ==> n1 == n2;

Lemma requests {
    invariant client_nodes: forall (c: Client) :: c.owner is Node && c.next is Node;
    invariant reshard_next: forall (e: eReshard) :: inflight e ==> e.reshard_to is Node;
    invariant reshard_to_node: forall (e: eReshard, c: Client) :: e targets c ==> !inflight e;
    invariant transfer_to_node: forall (e: eTransfer, c: Client) :: e targets c ==> !inflight e;
}
Proof {
    prove requests;
}

Theorem Safety {
    invariant transfer_means_no_owner:
        forall (e1: eTransfer, n: Node) ::
            inflight e1 ==> !owns(n, e1.key);
    invariant unique_key_transfer:
        forall (e1: eTransfer, e2: eTransfer) :: 
            inflight e1 && inflight e2 && e1.key == e2.key ==> e1 == e2;
    invariant transfer_means_not_own:
        forall (e: eTransfer) :: inflight e ==> !owns(e.source, e.key);
    invariant unique_owner:
        forall (k: tKey, n1: Node, n2: Node) ::
            owns(n1, k) && owns(n2, k) ==> n1 == n2;
}
Proof of_Safety {
    prove Safety using requests;
    prove default using requests;
}
