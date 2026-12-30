from sim import *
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
# ---- Theorem 5.2 with queue + pause between label and enqueue
class C(Mach):
    def on_m(s,n): yield ('send',s.sink,'ack',n)
    def setup(s,k): s.sink=k
class Sink(Mach):
    def on_ack(s,n): return; yield
class A(Mach):
    def entry(s,c,n): yield ('send',c,'m',n)
class Q(Mach):
    def entry(s,c):
        b=yield ('choose',2)
        yield ('send',c,'m',1+b); yield ('send',c,'m',2-b)
class MR(Mach):
    def entry(s):
        c=yield ('new','C',(Ref(s.me),)); yield ('new','R',(c,))
    def on_ack(s,n): return; yield
class R(Mach):
    def entry(s,c): 
        yield ('new','A',(c,1)); yield ('send',c,'m',2)
for gap in (False,True):
    K={'Sink':Sink,'C':C,'A':A,'Main':MR}
    B={'C':'queue'}
    r=explore(Sys({**K,'R':R},B,'Main',component={'R'},gap=gap)); q=explore(Sys({**K,'R':Q},B,'Main',component={'R'},gap=gap))
    proj=lambda ts:{tuple(l for l in t if l[0]=='m') for t in ts}
    say('queue gap',gap,'| R sends same m-traces as Q:',proj(r[0])<=proj(q[0]),'| P||R refines P||Q:',included(r[0],q[0]))
# ---- creation numbers: bank makes a hidden Timer, client a visible one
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
    say('Timer numbering, count only visible creations =',cvo,'->',included(f(ST)[0],f(ST0)[0]))
