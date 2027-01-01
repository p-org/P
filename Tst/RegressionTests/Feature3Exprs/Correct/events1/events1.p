event eAllocateRequest: event;

machine Main [buffer = queue] {
    start state Init {
        entry
        {
            var myevents: set[event];
            var myevent: event;
            myevent = eAllocateRequest;
            myevents.add(eAllocateRequest);
            send this, eAllocateRequest, eAllocateRequest;
            print(f"myevents: {myevents}");
            assert ((myevent in myevents) && eAllocateRequest == myevent);
        }
        ignore eAllocateRequest;
    }

}