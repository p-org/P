from sim_s import *
def say(*a): print(*a)
# ---- modules
class Client(Mach):            # asserts replies come in order
    last=0
    def entry(s,srv): yield ('send',srv,'req',Ref(s.me))
    def on_r(s,n):
        assert n>s.last, 'Client: replies out of order'
        s.last=n
        return; yield
class AbsClient(Mach):
    def entry(s,srv): yield ('send',srv,'req',Ref(s.me))
    def on_r(s,n): return; yield
class Server(Mach):            # worker 1 = itself; worker 2 = helper
    def on_req(s,c):
        h=yield ('new','Helper',())
        yield ('send',c,'r',1)
        yield ('send',h,'nxt',c)
class Helper(Mach):
    def on_nxt(s,c): yield ('send',c,'r',2)
class AbsServer(Mach):
    def on_req(s,c):
        yield ('send',c,'r',1); yield ('send',c,'r',2)
class Main(Mach):
    def entry(s):
        a=yield ('new','Server',()); yield ('new','Client',(a,))
def S(c,sv,buf,**k):
    return Sys({'Client':c,'Server':sv,'Helper':Helper,'Main':Main},{'Client':buf,'Server':buf,'Helper':buf},'Main',component={'Server'},**k)
for buf,gap in (('bag',0),('perSender',0),('queue',0),('queue',1)):
    k=dict(gap=bool(gap))
    say('== buffer',buf,'gap' if gap else '')
    cs=explore(S(Client,AbsServer,buf,**k)); ss=explore(S(AbsClient,Server,buf,**k)); aa=explore(S(AbsClient,AbsServer,buf,**k)); full=explore(S(Client,Server,buf,**k))
    say(' clientSafe    ', cs[1] or 'PASS'); say(' serverSafe    ', ss[1] or 'PASS')
    say(' clientFaithful', included(cs[0],aa[0])); say(' serverFaithful', included(ss[0],aa[0]))
    say(' compose Client,Server directly:', full[1] or 'PASS')
class Tm(Mach): 
    def on_start(s,v): return; yield
class CT(Mach):
    def entry(s,srv):
        t=yield ('new','Timer',()); yield ('send',t,'start',0)
class ST(Mach):
    def entry(s): yield ('new','Timer',())
class ST0(Mach): pass
for cvo in (False,True):
    f=lambda sv:explore(Sys({'Client':CT,'Server':sv,'Timer':Tm,'Main':Main},{},'Main',component={'Server'},count_visible_only=cvo))
