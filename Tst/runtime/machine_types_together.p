//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, rust-emit
// Machines of different types meet in a place of type `machine`, and can be compared.

event eGo;

machine Server {
    ignore eGo;
}

machine Client {
    ignore eGo;
}

machine Main {
    var server: Server;
    var client: Client;
    var anyone: machine;
    var perhaps: option[machine];

    start state Init {
        entry {
            server = new Server();
            client = new Client();
            var both = [server, client];
            both.append(this);
            var all = {client, server, this};
            var names = {server: "server", client: "client"};
            var one = if (both[0] == server) client else server;
            assert one == client;
            one = this;
            assert both.size() == 3 && all.size() == 3 && names[client] == "client";
            assert client in all && !(client in {server}) && client != server;
            anyone = server;
            perhaps = client;
            assert perhaps == client && anyone as Server == server;
            var first: set[machine] = {n for n in both if n != client};
            assert first == {server, this};
            // What stands next to a server can be any machine.
            assert server != (if (anyone == server) client else server);
            assert (if (anyone == server) client else this) != server;
            assert (if (anyone == server) client else server) in [client];
            var nested = if (one == client) server else if (one == server) client else this;
            assert nested == this;
            var chosen = [server, if (one == this) client else server];
            assert chosen == [server, client];
            var holds: option[Server] = server;
            assert holds != client && holds == anyone;
            assert perhaps == (if (one == this) client else none);
            send all [server, client], eGo;
            for (m in both) {
                send m, eGo;
            }
        }
        ignore eGo;
    }
}

test tc {
    system { Main, Server, Client };
    main Main;
}
