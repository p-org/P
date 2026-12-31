// Creates a server and its clients.
machine Driver(clients: int) {
    start state Init {
        entry {
            var server = new Server();
            for (i in 0 ..< clients) {
                new Client(server, 3);
            }
        }
    }
}

test oneClient {
    system { Client, Server };
    main Driver(1);
    check Answered;
}

test threeClients {
    system { Client, Server };
    main Driver(3);
    check Answered;
}
