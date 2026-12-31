//@ mode: compile-fail
//@ verify-lsp: true
// A variable of type `Server` holds a `Server`, even if a `Client` takes the same events.

event eGo;
event eServer: Server;
event eBoth: (server: Server, client: Client);

machine Server {
    ignore eGo, eServer, eBoth;
}

machine Client {
    ignore eGo, eServer, eBoth;
}

machine Holder(server: Server) {
    ignore eGo;
}

machine Main {
    var server: Server;
    var client: Client;
    var anyone: machine;
    var servers: set[Server];
    var all: set[machine];
    var perhaps: option[Server];

    start state Init {
        entry {
            server = new Client(); //~ ERROR E0201: expected 'Server', found 'Client'
            server = this; //~ ERROR E0201: expected 'Server', found 'Main'
            server = anyone; //~ ERROR E0201: expected 'Server', found 'machine'
            servers.add(client); //~ ERROR E0201: expected 'Server', found 'Client'
            servers = {new Server(), client}; //~ ERROR E0201: expected 'Server', found 'Client'
            servers = all; //~ ERROR E0201: expected 'set[Server]', found 'set[machine]'
            perhaps = client; //~ ERROR E0201: expected 'option[Server]', found 'Client'
            send server, eServer, client; //~ ERROR E0201: expected 'Server', found 'Client'
            send server, eBoth, (server = client, client = server); //~ ERROR E0201: expected '(server: Server, client: Client)', found '(server: Client, client: Server)'
            new Holder(client); //~ ERROR E0201: expected 'Server', found 'Client'
            tell(client); //~ ERROR E0201: expected 'Server', found 'Client'
            server = if ($) server else client; //~ ERROR E0201: expected 'Server', found 'Client'
            assert {server} == {client}; //~ ERROR E0201: expected 'Server', found 'Client'
            server = client as Server; //~ ERROR E0203: cannot cast 'Client' as 'Server'
        }
        ignore eGo;
    }

    fun tell(s: Server) {
        send s, eGo;
    }

    fun first(): Server {
        return client; //~ ERROR E0201: expected 'Server', found 'Client'
    }
}

test tc {
    system { Main, Server, Client, Holder };
    main Main;
}
