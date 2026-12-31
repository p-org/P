//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, rust-emit
//@ verify-fmt: true

// Each reserved word of P can name a field, also where the word means something in Rust.
type tAll = (announce: int, any: int, as: int, assert: int, assume: int, axiom: int, bool: int, break: int, case: int, choose: int, cold: int, compose: int, continue: int, creates: int, data: int, default: int, defer: int, do: int, else: int, ensures: int, entry: int, enum: int, event: int, eventset: int, except: int, exists: int, exit: int, false: int, float: int, forall: int, foreach: int, format: int, fun: int, goto: int, halt: int, hidee: int, hidei: int, hot: int, if: int, ignore: int, implementation: int, in: int, inflight: int, int: int, interface: int, invariant: int, is: int, keys: int, Lemma: int, machine: int, main: int, map: int, module: int, new: int, null: int, observes: int, on: int, pairwise: int, param: int, paramtest: int, print: int, Proof: int, prove: int, pure: int, raise: int, receive: int, receives: int, refines: int, rename: int, requires: int, return: int, safe: int, scenario: int, send: int, sends: int, sent: int, seq: int, set: int, sizeof: int, spec: int, start: int, state: int, string: int, targets: int, test: int, Theorem: int, this: int, to: int, true: int, type: int, union: int, using: int, values: int, var: int, while: int, wise: int, with: int);
event eAll: (from: machine, all: tAll, in: map[string, (type: int)]);

machine Server {
    var all: tAll;
    var state_: (state: int, with: (event: int, on: bool));

    on eAll do (msg) {
        all = msg.all;
        all.announce += 1;
        all.any += 1;
        all.as += 1;
        all.assert += 1;
        all.assume += 1;
        all.axiom += 1;
        all.bool += 1;
        all.break += 1;
        all.case += 1;
        all.choose += 1;
        all.cold += 1;
        all.compose += 1;
        all.continue += 1;
        all.creates += 1;
        all.data += 1;
        all.default += 1;
        all.defer += 1;
        all.do += 1;
        all.else += 1;
        all.ensures += 1;
        all.entry += 1;
        all.enum += 1;
        all.event += 1;
        all.eventset += 1;
        all.except += 1;
        all.exists += 1;
        all.exit += 1;
        all.false += 1;
        all.float += 1;
        all.forall += 1;
        all.foreach += 1;
        all.format += 1;
        all.fun += 1;
        all.goto += 1;
        all.halt += 1;
        all.hidee += 1;
        all.hidei += 1;
        all.hot += 1;
        all.if += 1;
        all.ignore += 1;
        all.implementation += 1;
        all.in += 1;
        all.inflight += 1;
        all.int += 1;
        all.interface += 1;
        all.invariant += 1;
        all.is += 1;
        all.keys += 1;
        all.Lemma += 1;
        all.machine += 1;
        all.main += 1;
        all.map += 1;
        all.module += 1;
        all.new += 1;
        all.null += 1;
        all.observes += 1;
        all.on += 1;
        all.pairwise += 1;
        all.param += 1;
        all.paramtest += 1;
        all.print += 1;
        all.Proof += 1;
        all.prove += 1;
        all.pure += 1;
        all.raise += 1;
        all.receive += 1;
        all.receives += 1;
        all.refines += 1;
        all.rename += 1;
        all.requires += 1;
        all.return += 1;
        all.safe += 1;
        all.scenario += 1;
        all.send += 1;
        all.sends += 1;
        all.sent += 1;
        all.seq += 1;
        all.set += 1;
        all.sizeof += 1;
        all.spec += 1;
        all.start += 1;
        all.state += 1;
        all.string += 1;
        all.targets += 1;
        all.test += 1;
        all.Theorem += 1;
        all.this += 1;
        all.to += 1;
        all.true += 1;
        all.type += 1;
        all.union += 1;
        all.using += 1;
        all.values += 1;
        all.var += 1;
        all.while += 1;
        all.wise += 1;
        all.with += 1;
        state_.with.event += msg.in["a"].type;
        state_ = (state = state_.with.event, with = (event = 1, on = true));
        send msg.from, eAll, (from = this, all = all, in = msg.in);
    }
}

machine Client {
    entry {
        var all = (announce = 0, any = 1, as = 2, assert = 3, assume = 4, axiom = 5, bool = 6, break = 7, case = 8, choose = 9, cold = 10, compose = 11, continue = 12, creates = 13, data = 14, default = 15, defer = 16, do = 17, else = 18, ensures = 19, entry = 20, enum = 21, event = 22, eventset = 23, except = 24, exists = 25, exit = 26, false = 27, float = 28, forall = 29, foreach = 30, format = 31, fun = 32, goto = 33, halt = 34, hidee = 35, hidei = 36, hot = 37, if = 38, ignore = 39, implementation = 40, in = 41, inflight = 42, int = 43, interface = 44, invariant = 45, is = 46, keys = 47, Lemma = 48, machine = 49, main = 50, map = 51, module = 52, new = 53, null = 54, observes = 55, on = 56, pairwise = 57, param = 58, paramtest = 59, print = 60, Proof = 61, prove = 62, pure = 63, raise = 64, receive = 65, receives = 66, refines = 67, rename = 68, requires = 69, return = 70, safe = 71, scenario = 72, send = 73, sends = 74, sent = 75, seq = 76, set = 77, sizeof = 78, spec = 79, start = 80, state = 81, string = 82, targets = 83, test = 84, Theorem = 85, this = 86, to = 87, true = 88, type = 89, union = 90, using = 91, values = 92, var = 93, while = 94, wise = 95, with = 96);
        send new Server(), eAll, (from = this, all = all, in = {"a": (type = 4)});
    }
    on eAll do (msg) {
        var all = msg.all;
        var sum = 0;
        sum += all.announce + all.any + all.as + all.assert + all.assume + all.axiom;
        sum += all.bool + all.break + all.case + all.choose + all.cold + all.compose;
        sum += all.continue + all.creates + all.data + all.default + all.defer + all.do;
        sum += all.else + all.ensures + all.entry + all.enum + all.event + all.eventset;
        sum += all.except + all.exists + all.exit + all.false + all.float + all.forall;
        sum += all.foreach + all.format + all.fun + all.goto + all.halt + all.hidee;
        sum += all.hidei + all.hot + all.if + all.ignore + all.implementation + all.in;
        sum += all.inflight + all.int + all.interface + all.invariant + all.is + all.keys;
        sum += all.Lemma + all.machine + all.main + all.map + all.module + all.new;
        sum += all.null + all.observes + all.on + all.pairwise + all.param + all.paramtest;
        sum += all.print + all.Proof + all.prove + all.pure + all.raise + all.receive;
        sum += all.receives + all.refines + all.rename + all.requires + all.return + all.safe;
        sum += all.scenario + all.send + all.sends + all.sent + all.seq + all.set;
        sum += all.sizeof + all.spec + all.start + all.state + all.string + all.targets;
        sum += all.test + all.Theorem + all.this + all.to + all.true + all.type;
        sum += all.union + all.using + all.values + all.var + all.while + all.wise;
        sum += all.with;
        assert sum == 4753, format("{0}", sum);
    }
}

test tcFields {
    system { Client, Server };
    main Client;
}
