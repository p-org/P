/-
EPaxos*: the argument for Agreement, as lemmas about one world. See `Examples/EPaxos/Model.lean`
for the outline.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

/-- Two values agree: the same payload, and dependencies with the same members. -/
def Same (c1 : Int) (d1 : PSet tId) (c2 : Int) (d2 : PSet tId) : Prop := c1 = c2 ∧ d1.Equiv d2

theorem Same.rfl {c d} : Same c d c d := ⟨Eq.refl c, fun _ => Eq.refl _⟩

theorem Same.symm {c1 d1 c2 d2} (h : Same c1 d1 c2 d2) : Same c2 d2 c1 d1 :=
  ⟨h.1.symm, fun x => (h.2 x).symm⟩

theorem Same.trans {c1 d1 c2 d2 c3 d3} (h1 : Same c1 d1 c2 d2) (h2 : Same c2 d2 c3 d3) :
    Same c1 d1 c3 d3 :=
  ⟨h1.1.trans h2.1, fun x => (h1.2 x).trans (h2.2 x)⟩

/-! ## The slow path

`slow_core` is about one world and one recovery whose coordinator has heard from a quorum:
when a quorum accepted a value at a lower ballot, the recovery holds a committed or an
accepted answer, and the answer it keeps has that value. It assumes the claim for the
proposals in between. -/

theorem slow_core (g : GW) (hkind : replicas_kind g)
    (hacacks : ac_acks g) (hrcacks : rc_acks g) (haco : ac_owner g)
    (hacr : ac_replied g) (hrcr : rc_replied g) (hbmax : rc_bmax g) (hflags : rc_flags g)
    (hvfrom : rc_vfrom g) (hv : rc_v g) (hvd : rc_v_deps g) (htop : rc_top g)
    (hgap : vote_gap g)
    (hshape : recok_abal g)
    (hral : reply_accepted_leader g) (hrap : reply_accepted_proposed g)
    (hrav : reply_accepted_value g) (hravd : reply_accepted_deps g)
    (hrcl : reply_committed_leader g) (hrcs : reply_committed_slow g)
    (hrcsd : reply_committed_slow_deps g) (hrcfk : reply_committed_fast_known g) (hb : bounds g)
    (l1 : MachineRef) (hl1 : is_Replica l1 g) (k1 : tKey) (a1 : tAc)
    (hac : (g.machines l1).fields.Replica_ac.get k1 = some a1)
    (hq1 : qsize ≤ (a1.acks.card : Int))
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a)
    (hq2 : qsize ≤ (a.acks.card : Int))
    (hinst : k1.cid = k2.cid) (hlt : k1.bal < k2.bal)
    (ih : ∀ (l : MachineRef) (k : tKey) (d : tAc), is_Replica l g → k.cid = k1.cid →
      k1.bal < k.bal → k.bal < k2.bal → (g.machines l).fields.Replica_ac.get k = some d →
      Same a1.cmd a1.deps d.cmd d.deps) :
    (a.com = true ∨ a.acc = true) ∧ Same a1.cmd a1.deps a.vcmd a.vdeps := by
  -- a replica of both quorums
  have hsub1 : ∀ y, a1.acks.mem y = true → replicas.mem y = true :=
    fun y hy => hacacks ⟨l1⟩ hl1 k1 a1 y hac hy
  have hsub2 : ∀ y, a.acks.mem y = true → replicas.mem y = true :=
    fun y hy => hrcacks ⟨l2⟩ hl2 k2 a y hrc hy
  obtain ⟨y, hy1, hy2⟩ :=
    PSet.quorum_intersect hsub1 hsub2 (by unfold qsize at hq1 hq2; have := hb.2.2.1; omega)
  obtain ⟨e2, he2, hs2, hsnd2, hin2, hb2⟩ := hacr ⟨l1⟩ hl1 k1 a1 y hac hy1
  obtain ⟨e1, he1, hs1, hsnd1, hin1, hb1⟩ := hrcr ⟨l2⟩ hl2 k2 a y hrc hy2
  -- its answer reports its vote at `k1`, or a later one
  have hg := hgap e1 he1 e2 he2 hs1 hs2 (hsnd1.trans hsnd2.symm)
    (hin1.trans (hinst.symm.trans hin2.symm)) (by rw [hb2, hb1]; exact hlt)
  rw [hb2] at hg
  obtain ⟨hge, hni, hnp⟩ := hg
  have hle := hbmax ⟨l2⟩ hl2 k2 a e1 he1 hrc hs1 (by rw [hsnd1]; exact hy2) hin1 hb1
  have hk1b : k1.bal ≥ 0 := (haco ⟨l1⟩ hl1 k1 (mem_of_get hac)).1
  have hca : a.com = true ∨ a.acc = true := by
    by_cases h0 : a.bmax = 0
    · have hab : (eRecoverOK_payload_of e1).abal = a.bmax := by omega
      have hfl := hflags ⟨l2⟩ hl2 k2 a e1 he1 hrc hs1 (by rw [hsnd1]; exact hy2) hin1 hb1 hab
      cases hph : (eRecoverOK_payload_of e1).phase with
      | Initial => exact absurd hph hni
      | PreAccepted => exact absurd hph hnp
      | Accepted => exact Or.inr (hfl.2 hph)
      | Committed => exact Or.inl (hfl.1 hph)
    · cases hc : a.com with
      | true => exact Or.inl rfl
      | false => exact Or.inr (htop ⟨l2⟩ hl2 k2 a hrc h0 hc)
  refine ⟨hca, ?_⟩
  -- the answer the recovery keeps
  have hvm := hvfrom ⟨l2⟩ hl2 k2 a hrc hca
  obtain ⟨e3, he3, hs3, hsnd3, hin3, hb3⟩ := hrcr ⟨l2⟩ hl2 k2 a a.vfrom hrc hvm
  obtain ⟨hab3, hc3, hcom3, hacc3⟩ := hv ⟨l2⟩ hl2 k2 a e3 he3 hrc hca hs3 hsnd3 hin3 hb3
  have hd3 := hvd ⟨l2⟩ hl2 k2 a e3 he3 hrc hca hs3 hsnd3 hin3 hb3
  have hsh3 := hshape e3 he3 hs3
  have hbm : k1.bal ≤ a.bmax := by omega
  -- the proposal at `bmax` has `a1`'s value
  have hprop : ∀ (lw : MachineRef) (d : tAc), is_Replica lw g →
      (g.machines lw).fields.Replica_ac.get
        { cid := (eRecoverOK_payload_of e3).cid, bal := (eRecoverOK_payload_of e3).abal } =
          some d →
      Same a1.cmd a1.deps d.cmd d.deps := by
    intro lw d hlw hd
    by_cases hw : a.bmax = k1.bal
    · have hk : ({ cid := (eRecoverOK_payload_of e3).cid,
                   bal := (eRecoverOK_payload_of e3).abal } : tKey) = k1 := by
        have h1 : (eRecoverOK_payload_of e3).cid = k1.cid := hin3.trans hinst.symm
        have h2 : (eRecoverOK_payload_of e3).abal = k1.bal := by omega
        rw [h1, h2]
      rw [hk] at hd
      have ho1 : l1 = leader k1.cid k1.bal := (haco ⟨l1⟩ hl1 k1 (mem_of_get hac)).2
      have ho2 : lw = leader k1.cid k1.bal := (haco ⟨lw⟩ hlw k1 (mem_of_get hd)).2
      rw [ho2, ← ho1, hac] at hd
      cases hd
      exact Same.rfl
    · exact ih lw _ d hlw (hin3.trans hinst.symm)
        (by show k1.bal < (eRecoverOK_payload_of e3).abal; omega)
        (by show (eRecoverOK_payload_of e3).abal < k2.bal; rw [← hb3]; exact hsh3.2) hd
  obtain ⟨lw, hlwd⟩ : ∃ lw, lw = leader (eRecoverOK_payload_of e3).cid
      (eRecoverOK_payload_of e3).abal := ⟨_, rfl⟩
  cases hc : a.com with
  | true =>
    have hph := hcom3 hc
    have hlw : is_Replica lw g := (hkind lw).mp (hlwd ▸ hrcl e3 he3 hs3 hph)
    cases hgd : (g.machines lw).fields.Replica_ac.get
        { cid := (eRecoverOK_payload_of e3).cid, bal := (eRecoverOK_payload_of e3).abal } with
    | some d =>
      have hval := hrcs e3 he3 ⟨lw⟩ hlw d hs3 hph hgd
      have hvald := hrcsd e3 he3 ⟨lw⟩ hlw d hs3 hph hgd
      exact (hprop lw d hlw hgd).trans ⟨hval.2.trans hc3, fun x => (hvald x).trans (hd3 x)⟩
    | none =>
      -- committed on the fast path: but `l1` proposed at ballot 0
      exfalso
      have h0 := (hrcfk e3 he3 ⟨lw⟩ hlw hs3 hph hlwd (not_mem_of_get_none hgd)).1
      have hk : ({ cid := (eRecoverOK_payload_of e3).cid,
                   bal := (eRecoverOK_payload_of e3).abal } : tKey) = k1 := by
        have h1 : (eRecoverOK_payload_of e3).cid = k1.cid := hin3.trans hinst.symm
        have h2 : (eRecoverOK_payload_of e3).abal = k1.bal := by omega
        rw [h1, h2]
      have ho1 : l1 = leader k1.cid k1.bal := (haco ⟨l1⟩ hl1 k1 (mem_of_get hac)).2
      have ho2 : lw = leader k1.cid k1.bal := by
        rw [hlwd, hin3.trans hinst.symm]
        have h2 : (eRecoverOK_payload_of e3).abal = k1.bal := by omega
        rw [h2]
      rw [hk, ho2, ← ho1, hac] at hgd
      cases hgd
  | false =>
    have hph := hacc3 hc
    have hlw : is_Replica lw g := (hkind lw).mp (hlwd ▸ hral e3 he3 hs3 hph)
    have hmem := hrap e3 he3 ⟨lw⟩ hlw hs3 hph hlwd
    obtain ⟨d, hd⟩ := get_of_mem hmem
    have hval := hrav e3 he3 ⟨lw⟩ hlw d hs3 hph hd
    have hvald := hravd e3 he3 ⟨lw⟩ hlw d hs3 hph hd
    exact (hprop lw d hlw hd).trans ⟨hval.trans hc3, fun x => (hvald x).trans (hd3 x)⟩

/-- The arguments of `slow_core` that are invariants. -/
theorem slow_core' (g : GW) (hc : config g) (hsd : senders g) (hsz : sizes g) (ho : owners g)
    (hrec : records g) (hacc : accepted g) (hpm : promises g) (hrcv : recovery g)
    (hdec : reported g) (hw : witnesses g)
    (l1 : MachineRef) (hl1 : is_Replica l1 g) (k1 : tKey) (a1 : tAc)
    (hac : (g.machines l1).fields.Replica_ac.get k1 = some a1)
    (hq1 : qsize ≤ (a1.acks.card : Int))
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a)
    (hq2 : qsize ≤ (a.acks.card : Int))
    (hinst : k1.cid = k2.cid) (hlt : k1.bal < k2.bal)
    (ih : ∀ (l : MachineRef) (k : tKey) (d : tAc), is_Replica l g → k.cid = k1.cid →
      k1.bal < k.bal → k.bal < k2.bal → (g.machines l).fields.Replica_ac.get k = some d →
      Same a1.cmd a1.deps d.cmd d.deps) :
    (a.com = true ∨ a.acc = true) ∧ Same a1.cmd a1.deps a.vcmd a.vdeps :=
  slow_core g (config.replicas_kind hc) (senders.ac_acks hsd) (senders.rc_acks hsd)
    (owners.ac_owner ho) (witnesses.ac_replied hw) (witnesses.rc_replied hw)
    (recovery.rc_bmax hrcv) (recovery.rc_flags hrcv) (recovery.rc_vfrom hrcv)
    (recovery.rc_v hrcv) (recovery.rc_v_deps hrcv) (recovery.rc_top hrcv) (promises.vote_gap hpm)
    (records.recok_abal hrec) (accepted.reply_accepted_leader hacc)
    (accepted.reply_accepted_proposed hacc) (accepted.reply_accepted_value hacc)
    (accepted.reply_accepted_deps hacc) (reported.reply_committed_leader hdec)
    (reported.reply_committed_slow hdec) (reported.reply_committed_slow_deps hdec)
    (reported.reply_committed_fast_known hdec) (sizes.bounds hsz)
    l1 hl1 k1 a1 hac hq1 l2 hl2 k2 a hrc hq2 hinst hlt ih

/-- The value `a1` that `l1` proposed at `k1` and a quorum accepted is the one every
proposal above `k1` has. -/
theorem commit_agrees (g : GW) (hc : config g) (hsd : senders g) (hsz : sizes g)
    (ho : owners g) (hstg : stages g) (hrec : records g) (hacc : accepted g) (hpm : promises g)
    (hrcv : recovery g) (hdec : reported g) (hev : evidence g) (hout : outcomes g)
    (hw : witnesses g)
    (l1 : MachineRef) (hl1 : is_Replica l1 g) (k1 : tKey) (a1 : tAc)
    (hac : (g.machines l1).fields.Replica_ac.get k1 = some a1)
    (hq1 : qsize ≤ (a1.acks.card : Int)) :
    ∀ (l2 : MachineRef) (k2 : tKey) (a2 : tAc), is_Replica l2 g → k2.cid = k1.cid →
      k1.bal < k2.bal → (g.machines l2).fields.Replica_ac.get k2 = some a2 →
      a1.cmd = a2.cmd ∧ a1.deps.Equiv a2.deps := by
  intro l2 k2 a2 hl2 hin hlt ha2
  suffices step : ∀ (n : Nat) (l2 : MachineRef) (k2 : tKey) (a2 : tAc), is_Replica l2 g →
      k2.cid = k1.cid → k1.bal < k2.bal → (k2.bal - k1.bal).toNat ≤ n →
      (g.machines l2).fields.Replica_ac.get k2 = some a2 →
      Same a1.cmd a1.deps a2.cmd a2.deps from
    step _ l2 k2 a2 hl2 hin hlt (Nat.le_refl _) ha2
  intro n
  induction n with
  | zero => intro l2 k2 a2 _ _ hlt hn _; omega
  | succ n ih =>
    intro l2 k2 a2 hl2 hin hlt hn ha2
    have hk1b : k1.bal ≥ 0 := (owners.ac_owner ho ⟨l1⟩ hl1 k1 (mem_of_get hac)).1
    have hne0 : k2.bal ≠ 0 := by omega
    obtain ⟨a, ha⟩ := get_of_mem (owners.ac_recovery ho ⟨l2⟩ hl2 k2 (mem_of_get ha2) hne0)
    have hst3 : a.stage = 3 := stages.ac_ended hstg ⟨l2⟩ hl2 k2 a ha (mem_of_get ha2)
    have hq2 : qsize ≤ (a.acks.card : Int) :=
      evidence.rc_quorum hev ⟨l2⟩ hl2 k2 a ha (by omega)
    obtain ⟨hca, hs⟩ := slow_core' g hc hsd hsz ho hrec hacc hpm hrcv hdec hw l1 hl1 k1 a1 hac hq1
      l2 hl2 k2 a ha hq2 hin.symm hlt
      (fun l k d hl hk h1 h2 hd => ih l k d hl hk h1 (by omega) hd)
    -- the recovery ended at line 54 or 55
    have hcases := evidence.out_range hev ⟨l2⟩ hl2 k2 a ha hst3
    by_cases h54 : a.out = 54
    · obtain ⟨-, -, h1⟩ := outcomes.out_54 hout ⟨l2⟩ hl2 k2 a a2 ha ha2 h54
      have h2 := outcomes.out_54_deps hout ⟨l2⟩ hl2 k2 a a2 ha ha2 h54
      exact hs.trans ⟨h1.symm, fun x => (h2 x).symm⟩
    by_cases h55 : a.out = 55
    · obtain ⟨-, -, h1⟩ := outcomes.out_55 hout ⟨l2⟩ hl2 k2 a a2 ha ha2 h55
      have h2 := outcomes.out_55_deps hout ⟨l2⟩ hl2 k2 a a2 ha ha2 h55
      exact hs.trans ⟨h1.symm, fun x => (h2 x).symm⟩
    exfalso
    by_cases h56 : a.out = 56
    · obtain ⟨h1, h2, -⟩ := outcomes.out_56 hout ⟨l2⟩ hl2 k2 a a2 ha ha2 h56
      rcases hca with h | h
      · rw [h1] at h; cases h
      · rw [h2] at h; cases h
    by_cases h80 : a.out = 80
    · obtain ⟨h1, h2, -⟩ := outcomes.out_80 hout ⟨l2⟩ hl2 k2 a a2 ha ha2 h80
      rcases hca with h | h
      · rw [h1] at h; cases h
      · rw [h2] at h; cases h
    obtain ⟨h1, h2, -⟩ := evidence.out_val hev ⟨l2⟩ hl2 k2 a ha hst3 h54 h55 h56 h80
    rcases hca with h | h
    · rw [h1] at h; cases h
    · rw [h2] at h; cases h

/-! ## The fast path

`f` is what the initial coordinator `l0` of `i` holds about `i`: its payload `f.cmd`, its
initial dependencies `f.deps`, and the replicas `f.eqs` that answered with exactly these
(the fast voters). A rival of `i` is a command `x ≠ i` outside `f.deps` whose initial
payload conflicts with `f.cmd` and whose initial dependencies do not have `i`. -/

/-- The lemmas the fast-path argument uses, of one world. -/
structure Inv (g : GW) : Prop where
  hc : config g
  hsd : senders g
  hsz : sizes g
  hld : leaders g
  hcf : conflict_facts g
  ho : owners g
  hstg : stages g
  hrec : records g
  hini : inits g
  hprr : prereplies g
  hcnd : candidates g
  hval : values g
  hvo : voters g
  hord : ordering g
  hph : phase1 g
  hvt : votes g
  hpm : promises g
  hrcv : recovery g
  hdec : decisions g
  hcd : committed g
  hrp : reported g
  hev : evidence g
  hout : outcomes g
  hvd : validated g
  hbl : belated g
  hivd : invalidated g
  hwt : waiting g
  hen : entries g
  hce : com_entries g
  hfp : fastpath g
  hw : witnesses g
  hacc : accepted g

theorem anyCom_spec (a : PSet tInv) (h : anyCom a = true) : ∃ y, y ∈ a ∧ y.com = true := by
  unfold anyCom at h
  obtain ⟨y, hy, hc⟩ := List.any_eq_true.mp h
  exact ⟨y, (mem_support_iff a y).mp hy, hc⟩

theorem anyOut_spec (a : PSet tInv) (q : PSet MachineRef) (h : anyOut a q = true) :
    ∃ y, y ∈ a ∧ ¬ y.cid.rep ∈ q := by
  unfold anyOut at h
  obtain ⟨y, hy, hc⟩ := List.any_eq_true.mp h
  refine ⟨y, (mem_support_iff a y).mp hy, ?_⟩
  intro hm
  have hm' : q.mem y.cid.rep = true := hm
  rw [hm'] at hc; cases hc

/-- A fast voter answered the initial coordinator with the initial dependencies. -/
theorem voter_reply (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f) (q : MachineRef)
    (hq : q ∈ f.eqs) :
    ∃ e, is_ePreAcceptOK e ∧ sent e g ∧ (ePreAcceptOK_payload_of e).sender = q ∧
      (ePreAcceptOK_payload_of e).cid = i ∧ (ePreAcceptOK_payload_of e).deps.Equiv f.deps := by
  have hqa := phase1.eqs_acks H.hph ⟨l0⟩ hl0 i f q hf hq
  obtain ⟨e, he, hs, hsnd, hcid⟩ := witnesses.acks_replied H.hw ⟨l0⟩ hl0 i f q hf hqa
  exact ⟨e, he, hs, hsnd, hcid,
    phase1.eqs_same H.hph ⟨l0⟩ hl0 i f e he hf hs (by rw [hsnd]; exact hq) hcid⟩

/-- A fast voter of `i` that pre-accepted a rival `x` answered with `i` among the rival's
dependencies (Invariant 8). -/
theorem voters_disjoint (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g)
    (i : tId) (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (lx : MachineRef) (hlx : is_Replica lx g) (x : tId) (fx : tPa)
    (hfx : (g.machines lx).fields.Replica_pa.get x = some fx) (hne : x ≠ i)
    (hconf : conflicts f.cmd fx.cmd = true) (hx : ¬ x ∈ f.deps)
    (q : MachineRef) (hq : q ∈ f.eqs) (e2 : Msg E) (he2 : is_ePreAcceptOK e2)
    (hs2 : sent e2 g) (hsnd2 : (ePreAcceptOK_payload_of e2).sender = q)
    (hcid2 : (ePreAcceptOK_payload_of e2).cid = x) :
    i ∈ (ePreAcceptOK_payload_of e2).deps := by
  obtain ⟨e1, he1, hs1, hsnd1, hcid1, hd1⟩ := voter_reply g H l0 hl0 i f hf q hq
  apply Classical.byContradiction
  intro hni
  have h := ordering.preok_order H.hord e1 he1 e2 he2 ⟨l0⟩ hl0 ⟨lx⟩ hlx f fx hs1 hs2
    (hsnd1.trans hsnd2.symm) (by rw [hcid1]; exact hf) (by rw [hcid2]; exact hfx) hconf
    (by rw [hcid1, hcid2]; exact fun h => hne h.symm) (by rw [hcid1]; exact hni)
  rw [hcid2] at h
  exact hx ((hd1 x).symm.trans h)

/-- A recovery of a rival `x` cannot pass line 57 once `i` has its fast quorum: the
replicas that pre-accepted `x` with its initial dependencies are not fast voters of `i`,
and the two sets are too large to be disjoint. This is where `n ≥ 2e + f + 1` is used. -/
theorem rival_not_validated (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g)
    (i : tId) (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int))
    (lx : MachineRef) (hlx : is_Replica lx g) (x : tId) (fx : tPa)
    (hfx : (g.machines lx).fields.Replica_pa.get x = some fx) (hne : x ≠ i)
    (hconf : conflicts f.cmd fx.cmd = true) (hx : ¬ x ∈ f.deps) (hix : ¬ i ∈ fx.deps)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k = some a) (hk : k.cid = x)
    (hpre : (a.pre.card : Int) ≥ (a.acks.card : Int) - fastFail)
    (hq : qsize ≤ (a.acks.card : Int)) : False := by
  have hsub1 : ∀ y, a.pre.mem y = true → replicas.mem y = true := fun y hy =>
    senders.rc_acks H.hsd ⟨l2⟩ hl2 k a y hrc (recovery.rc_pre_acks H.hrcv ⟨l2⟩ hl2 k a y hrc hy)
  have hsub2 : ∀ y, f.eqs.mem y = true → replicas.mem y = true := fun y hy =>
    senders.pa_acks H.hsd ⟨l0⟩ hl0 i f y hf (phase1.eqs_acks H.hph ⟨l0⟩ hl0 i f y hf hy)
  have hb := sizes.bounds H.hsz
  obtain ⟨q, hq1, hq2⟩ := PSet.quorum_intersect hsub1 hsub2
    (by unfold qsize at hq; unfold fsize at hF; omega)
  -- `q` pre-accepted `x` with `x`'s initial dependencies
  have hqa := recovery.rc_pre_acks H.hrcv ⟨l2⟩ hl2 k a q hrc hq1
  obtain ⟨e, he, hs, hsnd, hcid, hbal⟩ := witnesses.rc_replied H.hw ⟨l2⟩ hl2 k a q hrc hqa
  have hph := recovery.rc_pre H.hrcv ⟨l2⟩ hl2 k a e he hrc hs
    (by rw [hsnd]; exact hq1) hcid hbal
  have hdep := recovery.rc_pre_deps H.hrcv ⟨l2⟩ hl2 k a e he hrc hs
    (by rw [hsnd]; exact hq1) hcid hbal
  have hval := prereplies.recok_pre_value H.hprr e he ⟨lx⟩ hlx fx hs hph
    (by rw [hcid, hk]; exact hfx)
  have hvald := prereplies.recok_pre_deps H.hprr e he ⟨lx⟩ hlx fx hs hph
    (by rw [hcid, hk]; exact hfx)
  obtain ⟨p, hp, hsp, hsndp, hcidp⟩ := witnesses.promise_pre H.hw e he hs hph
  have hvd := promises.promise_voted_deps H.hpm e he p hp hs hsp hsndp.symm hcidp.symm hph
  have hin := voters_disjoint g H l0 hl0 i f hf lx hlx x fx hfx hne hconf hx q hq2 p hp hsp
    (hsndp.trans hsnd) (hcidp.trans (hcid.trans hk))
  -- so `i` is among `x`'s initial dependencies
  have h : fx.deps.mem i = true := by
    rw [← hvald i, ← hdep i, hvd i]; exact hin
  exact hix h

/-- A rival that took the fast path: its fast voters and `i`'s share a replica. -/
theorem fast_rival_blocked (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g)
    (i : tId) (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int))
    (lx : MachineRef) (hlx : is_Replica lx g) (x : tId) (fx : tPa)
    (hfx : (g.machines lx).fields.Replica_pa.get x = some fx) (hne : x ≠ i)
    (hconf : conflicts f.cmd fx.cmd = true) (hx : ¬ x ∈ f.deps) (hix : ¬ i ∈ fx.deps)
    (hfast : fx.fast = true) : False := by
  have hsub1 : ∀ y, fx.eqs.mem y = true → replicas.mem y = true := fun y hy =>
    senders.pa_acks H.hsd ⟨lx⟩ hlx x fx y hfx (phase1.eqs_acks H.hph ⟨lx⟩ hlx x fx y hfx hy)
  have hsub2 : ∀ y, f.eqs.mem y = true → replicas.mem y = true := fun y hy =>
    senders.pa_acks H.hsd ⟨l0⟩ hl0 i f y hf (phase1.eqs_acks H.hph ⟨l0⟩ hl0 i f y hf hy)
  have hb := sizes.bounds H.hsz
  have hFx := phase1.pa_fast H.hph ⟨lx⟩ hlx x fx hfx hfast
  obtain ⟨q, hq1, hq2⟩ := PSet.quorum_intersect hsub1 hsub2
    (by unfold fsize at hF hFx; omega)
  obtain ⟨e2, he2, hs2, hsnd2, hcid2, hd2⟩ := voter_reply g H lx hlx x fx hfx q hq1
  have hin := voters_disjoint g H l0 hl0 i f hf lx hlx x fx hfx hne hconf hx q hq2 e2 he2 hs2
    hsnd2 hcid2
  exact hix ((hd2 i).symm.trans hin)

/-- A rival that took the slow path at ballot 0, with dependencies that do not have `i`:
a replica of its quorum is a fast voter of `i`. -/
theorem slow_rival_blocked (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g)
    (i : tId) (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int))
    (lx : MachineRef) (hlx : is_Replica lx g) (x : tId) (fx : tPa)
    (hfx : (g.machines lx).fields.Replica_pa.get x = some fx) (hne : x ≠ i)
    (hconf : conflicts f.cmd fx.cmd = true) (hx : ¬ x ∈ f.deps) (hdone : fx.done = true)
    (hiu : ¬ i ∈ fx.udeps) : False := by
  have hsub1 : ∀ y, fx.acks.mem y = true → replicas.mem y = true := fun y hy =>
    senders.pa_acks H.hsd ⟨lx⟩ hlx x fx y hfx hy
  have hsub2 : ∀ y, f.eqs.mem y = true → replicas.mem y = true := fun y hy =>
    senders.pa_acks H.hsd ⟨l0⟩ hl0 i f y hf (phase1.eqs_acks H.hph ⟨l0⟩ hl0 i f y hf hy)
  have hb := sizes.bounds H.hsz
  have hQx := phase1.pa_done H.hph ⟨lx⟩ hlx x fx hfx hdone
  obtain ⟨q, hq1, hq2⟩ := PSet.quorum_intersect hsub1 hsub2
    (by unfold fsize at hF; unfold qsize at hQx; omega)
  obtain ⟨e2, he2, hs2, hsnd2, hcid2⟩ := witnesses.acks_replied H.hw ⟨lx⟩ hlx x fx q hfx hq1
  have hin := voters_disjoint g H l0 hl0 i f hf lx hlx x fx hfx hne hconf hx q hq2 e2 he2 hs2
    hsnd2 hcid2
  exact hiu (phase1.udeps_sup H.hph ⟨lx⟩ hlx x fx e2 he2 i hfx hs2 (by rw [hsnd2]; exact hq1)
    hcid2 hin)

/-- Proposition 17 of the paper, used against `i`'s fast quorum: no proposal for a rival
has another payload than `Nop` and dependencies without `i`. By induction on the ballot,
through how the proposal was chosen: on the slow path at ballot 0, from a committed or
accepted answer (an earlier proposal, or the fast path), or after validation. -/
theorem rival_not_proposed (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g)
    (i : tId) (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int)) :
    ∀ (n : Nat) (lw : MachineRef) (kx : tKey) (d : tAc), is_Replica lw g →
      (g.machines lw).fields.Replica_ac.get kx = some d → kx.bal.toNat ≤ n → kx.cid ≠ i →
      ¬ kx.cid ∈ f.deps → d.cmd ≠ 1 → ¬ i ∈ d.deps → conflicts f.cmd d.cmd = true →
      False := by
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro lw kx d hlw hd hn hne hx hd1 hid hconf
    have hown := owners.ac_owner H.ho ⟨lw⟩ hlw kx (mem_of_get hd)
    by_cases hb0 : kx.bal = 0
    · -- the slow path at ballot 0
      have hk : kx = { cid := kx.cid, bal := 0 } := by rw [← hb0]
      obtain ⟨fx, hfx⟩ := get_of_mem (owners.ac_start H.ho ⟨lw⟩ hlw kx (mem_of_get hd) hb0)
      have hsv := phase1.slow_value H.hph ⟨lw⟩ hlw kx.cid fx d hfx (by rw [← hk]; exact hd)
      have hsvd := phase1.slow_deps H.hph ⟨lw⟩ hlw kx.cid fx d hfx (by rw [← hk]; exact hd)
      have hss := stages.slow_started H.hstg ⟨lw⟩ hlw kx.cid fx hfx
        (by rw [← hk]; exact mem_of_get hd)
      exact slow_rival_blocked g H l0 hl0 i f hf hF lw hlw kx.cid fx hfx hne
        (by rw [← hsv]; exact hconf) hx hss.1 (fun h => hid ((hsvd i).trans h))
    · obtain ⟨a, ha⟩ := get_of_mem (owners.ac_recovery H.ho ⟨lw⟩ hlw kx (mem_of_get hd) hb0)
      have hst3 := stages.ac_ended H.hstg ⟨lw⟩ hlw kx a ha (mem_of_get hd)
      have hrange := evidence.out_range H.hev ⟨lw⟩ hlw kx a ha hst3
      -- a committed or accepted answer leads to an earlier proposal, or to the fast path
      have below : ∀ (e : Msg E), is_eRecoverOK e → sent e g →
          (eRecoverOK_payload_of e).cid = kx.cid → (eRecoverOK_payload_of e).ballot = kx.bal →
          ((eRecoverOK_payload_of e).phase = tPhase.Committed ∨
            (eRecoverOK_payload_of e).phase = tPhase.Accepted) →
          (eRecoverOK_payload_of e).cmd = d.cmd → (eRecoverOK_payload_of e).dep.Equiv d.deps →
          False := by
        intro e he hs hcid hbal hph hcmd hdep
        have hsh := records.recok_abal H.hrec e he hs
        obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader (eRecoverOK_payload_of e).cid
            (eRecoverOK_payload_of e).abal := ⟨_, rfl⟩
        have hne' : (eRecoverOK_payload_of e).cid ≠ i := by rw [hcid]; exact hne
        have hx' : ¬ (eRecoverOK_payload_of e).cid ∈ f.deps := by rw [hcid]; exact hx
        have hlt : (eRecoverOK_payload_of e).abal.toNat < n := by omega
        rcases hph with hph | hph
        · have hlv : is_Replica lv g :=
            (config.replicas_kind H.hc _).mp (hlvd ▸ reported.reply_committed_leader H.hrp e he hs hph)
          cases hgd : (g.machines lv).fields.Replica_ac.get
              { cid := (eRecoverOK_payload_of e).cid, bal := (eRecoverOK_payload_of e).abal } with
          | some d' =>
            have hv := reported.reply_committed_slow H.hrp e he ⟨lv⟩ hlv d' hs hph hgd
            have hvd := reported.reply_committed_slow_deps H.hrp e he ⟨lv⟩ hlv d' hs hph hgd
            exact ih _ hlt lv _ d' hlv hgd (Nat.le_refl _) hne' hx'
              (by rw [hv.2, hcmd]; exact hd1)
              (fun h => hid ((hdep i).symm.trans ((hvd i).symm.trans h)))
              (by rw [hv.2, hcmd]; exact hconf)
          | none =>
            obtain ⟨h0, hmem⟩ := reported.reply_committed_fast_known H.hrp e he ⟨lv⟩ hlv hs
              hph hlvd (not_mem_of_get_none hgd)
            obtain ⟨fx, hfx⟩ := get_of_mem hmem
            have hv := reported.reply_committed_fast H.hrp e he ⟨lv⟩ hlv fx hs hph
              (not_mem_of_get_none hgd) h0 hfx
            have hvd := reported.reply_committed_fast_deps H.hrp e he ⟨lv⟩ hlv fx hs hph
              (not_mem_of_get_none hgd) h0 hfx
            exact fast_rival_blocked g H l0 hl0 i f hf hF lv hlv _ fx hfx hne'
              (by rw [hv.2, hcmd]; exact hconf) hx'
              (fun h => hid ((hdep i).symm.trans ((hvd i).symm.trans h))) hv.1
        · have hlv : is_Replica lv g :=
            (config.replicas_kind H.hc _).mp (hlvd ▸ accepted.reply_accepted_leader H.hacc e he hs hph)
          have hmem := accepted.reply_accepted_proposed H.hacc e he ⟨lv⟩ hlv hs hph hlvd
          obtain ⟨d', hgd⟩ := get_of_mem hmem
          have hv := accepted.reply_accepted_value H.hacc e he ⟨lv⟩ hlv d' hs hph hgd
          have hvd := accepted.reply_accepted_deps H.hacc e he ⟨lv⟩ hlv d' hs hph hgd
          exact ih _ hlt lv _ d' hlv hgd (Nat.le_refl _) hne' hx'
            (by rw [hv, hcmd]; exact hd1)
            (fun h => hid ((hdep i).symm.trans ((hvd i).symm.trans h)))
            (by rw [hv, hcmd]; exact hconf)
      -- the answer kept at lines 54 and 55
      have kept : (a.com = true ∨ a.acc = true) → d.cmd = a.vcmd → d.deps.Equiv a.vdeps →
          False := by
        intro hca h1 h2
        have hvm := recovery.rc_vfrom H.hrcv ⟨lw⟩ hlw kx a ha hca
        obtain ⟨e3, he3, hs3, hsnd3, hin3, hb3⟩ :=
          witnesses.rc_replied H.hw ⟨lw⟩ hlw kx a a.vfrom ha hvm
        obtain ⟨-, hc3, hcom3, hacc3⟩ :=
          recovery.rc_v H.hrcv ⟨lw⟩ hlw kx a e3 he3 ha hca hs3 hsnd3 hin3 hb3
        have hd3 := recovery.rc_v_deps H.hrcv ⟨lw⟩ hlw kx a e3 he3 ha hca hs3 hsnd3 hin3 hb3
        refine below e3 he3 hs3 hin3 hb3 ?_ (hc3.trans h1.symm)
          (fun y => (hd3 y).trans (h2 y).symm)
        cases hc : a.com with
        | true => exact Or.inl (hcom3 hc)
        | false => exact Or.inr (hacc3 hc)
      -- the late answer of lines 77 and 78
      have late : a.late = true →
          (a.lphase = tPhase.Committed ∨ a.lphase = tPhase.Accepted) → d.cmd = a.lcmd →
          d.deps.Equiv a.ldeps → False := by
        intro hl hph h1 h2
        obtain ⟨e, he, hs, hsnd, hcid, hbal⟩ := witnesses.rc_lfrom H.hw ⟨lw⟩ hlw kx a ha hl
        obtain ⟨hp, hc3⟩ := recovery.rc_l H.hrcv ⟨lw⟩ hlw kx a e he ha hl hs hsnd hcid hbal
        have hd3 := recovery.rc_l_deps H.hrcv ⟨lw⟩ hlw kx a e he ha hl hs hsnd hcid hbal
        exact below e he hs hcid hbal (by rw [hp]; exact hph) (hc3.trans h1.symm)
          (fun y => (hd3 y).trans (h2 y).symm)
      rcases hrange with h | h | h | h | h | h | h | h | h | h | h | h | h
      · obtain ⟨hc, -, h1⟩ := outcomes.out_54 H.hout ⟨lw⟩ hlw kx a d ha hd h
        have h2 := outcomes.out_54_deps H.hout ⟨lw⟩ hlw kx a d ha hd h
        exact kept (Or.inl hc) h1 h2
      · obtain ⟨-, hc, h1⟩ := outcomes.out_55 H.hout ⟨lw⟩ hlw kx a d ha hd h
        have h2 := outcomes.out_55_deps H.hout ⟨lw⟩ hlw kx a d ha hd h
        exact kept (Or.inr hc) h1 h2
      · exact hd1 (outcomes.out_56 H.hout ⟨lw⟩ hlw kx a d ha hd h).2.2.2
      · -- line 64: validated
        obtain ⟨-, -, -, hpany, hpre⟩ := evidence.out_val H.hev ⟨lw⟩ hlw kx a ha hst3
          (by omega) (by omega) (by omega) (by omega)
        have hq := evidence.rc_quorum H.hev ⟨lw⟩ hlw kx a ha (by omega)
        have h1 := validated.out_64 H.hvd ⟨lw⟩ hlw kx a d ha hd (Or.inl h)
        have h2 := validated.out_64_deps H.hvd ⟨lw⟩ hlw kx a d ha hd (Or.inl h)
        have hrep := candidates.rc_cand_rep H.hcnd ⟨lw⟩ hlw kx a ha hpany
        have hlx : is_Replica kx.cid.rep g := (config.replicas_kind H.hc _).mp hrep
        obtain ⟨fx, hfx⟩ :=
          get_of_mem (candidates.rc_cand_sub H.hcnd ⟨lw⟩ hlw ⟨kx.cid.rep⟩ hlx kx a ha hpany rfl)
        have hv1 := candidates.rc_cand H.hcnd ⟨lw⟩ hlw ⟨kx.cid.rep⟩ hlx kx a fx ha hpany hfx
        have hv2 := candidates.rc_cand_deps H.hcnd ⟨lw⟩ hlw ⟨kx.cid.rep⟩ hlx kx a fx ha hpany hfx
        exact rival_not_validated g H l0 hl0 i f hf hF kx.cid.rep hlx kx.cid fx hfx hne
          (by rw [← hv1, ← h1]; exact hconf) hx
          (fun hh => hid ((h2 i).trans ((hv2 i).trans hh))) lw hlw kx a ha rfl hpre hq
      · exact hd1 (validated.out_65 H.hvd ⟨lw⟩ hlw kx a d ha hd h).2
      · exact hd1 (validated.out_66 H.hvd ⟨lw⟩ hlw kx a d ha hd h).2.2
      · exact hd1 (validated.out_71 H.hvd ⟨lw⟩ hlw kx a d ha hd h).2
      · -- line 73: validated
        obtain ⟨-, -, -, hpany, hpre⟩ := evidence.out_val H.hev ⟨lw⟩ hlw kx a ha hst3
          (by omega) (by omega) (by omega) (by omega)
        have hq := evidence.rc_quorum H.hev ⟨lw⟩ hlw kx a ha (by omega)
        have h1 := validated.out_64 H.hvd ⟨lw⟩ hlw kx a d ha hd (Or.inr h)
        have h2 := validated.out_64_deps H.hvd ⟨lw⟩ hlw kx a d ha hd (Or.inr h)
        have hrep := candidates.rc_cand_rep H.hcnd ⟨lw⟩ hlw kx a ha hpany
        have hlx : is_Replica kx.cid.rep g := (config.replicas_kind H.hc _).mp hrep
        obtain ⟨fx, hfx⟩ :=
          get_of_mem (candidates.rc_cand_sub H.hcnd ⟨lw⟩ hlw ⟨kx.cid.rep⟩ hlx kx a ha hpany rfl)
        have hv1 := candidates.rc_cand H.hcnd ⟨lw⟩ hlw ⟨kx.cid.rep⟩ hlx kx a fx ha hpany hfx
        have hv2 := candidates.rc_cand_deps H.hcnd ⟨lw⟩ hlw ⟨kx.cid.rep⟩ hlx kx a fx ha hpany hfx
        exact rival_not_validated g H l0 hl0 i f hf hF kx.cid.rep hlx kx.cid fx hfx hne
          (by rw [← hv1, ← h1]; exact hconf) hx
          (fun hh => hid ((h2 i).trans ((hv2 i).trans hh))) lw hlw kx a ha rfl hpre hq
      · exact hd1 (validated.out_75 H.hvd ⟨lw⟩ hlw kx a d ha hd h).2.2.2
      · obtain ⟨hl, hp, -, h1⟩ := belated.out_77 H.hbl ⟨lw⟩ hlw kx a d ha hd h
        have h2 := belated.out_77_deps H.hbl ⟨lw⟩ hlw kx a d ha hd h
        exact late hl (Or.inl hp) h1 h2
      · obtain ⟨hl, hp, h1⟩ := belated.out_78 H.hbl ⟨lw⟩ hlw kx a d ha hd h
        have h2 := belated.out_78_deps H.hbl ⟨lw⟩ hlw kx a d ha hd h
        exact late hl (Or.inr hp) h1 h2
      · exact hd1 (belated.out_79 H.hbl ⟨lw⟩ hlw kx a d ha hd h).2.2.2
      · exact hd1 (outcomes.out_80 H.hout ⟨lw⟩ hlw kx a d ha hd h).2.2.2.1

/-- A rival was not committed, at ballot `b`, with another payload than `Nop` and
dependencies without `i`: neither by the coordinator of `b` nor on the fast path. -/
theorem origin_blocked (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g)
    (i : tId) (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int)) (x : tId) (b : Int) (hne : x ≠ i) (hx : ¬ x ∈ f.deps)
    (lv : MachineRef) (hlv : is_Replica lv g)
    (hslow : ∀ d, (g.machines lv).fields.Replica_ac.get { cid := x, bal := b } = some d →
      d.cmd ≠ 1 ∧ ¬ i ∈ d.deps ∧ conflicts f.cmd d.cmd = true)
    (hfk : ¬ ({ cid := x, bal := b } : tKey) ∈ (g.machines lv).fields.Replica_ac →
      x ∈ (g.machines lv).fields.Replica_pa)
    (hfast : ∀ fx, ¬ ({ cid := x, bal := b } : tKey) ∈ (g.machines lv).fields.Replica_ac →
      (g.machines lv).fields.Replica_pa.get x = some fx →
      fx.fast = true ∧ ¬ i ∈ fx.deps ∧ conflicts f.cmd fx.cmd = true) : False := by
  cases hgd : (g.machines lv).fields.Replica_ac.get { cid := x, bal := b } with
  | some d =>
    obtain ⟨h1, h2, h3⟩ := hslow d hgd
    exact rival_not_proposed g H l0 hl0 i f hf hF _ lv _ d hlv hgd (Nat.le_refl _) hne hx h1 h2 h3
  | none =>
    obtain ⟨fx, hfx⟩ := get_of_mem (hfk (not_mem_of_get_none hgd))
    obtain ⟨h1, h2, h3⟩ := hfast fx (not_mem_of_get_none hgd) hfx
    exact fast_rival_blocked g H l0 hl0 i f hf hF lv hlv x fx hfx hne h3 hx h2 h1

/-! ### A recovery of `i`

`hL` says that the initial coordinator `l0` answers a `Recover` of `i` only with an
accepted or committed record: it has not answered at all before it takes the fast path,
and it has such a record afterwards. `ih` is the claim for the proposals below the
recovery's ballot. -/

/-- A committed or accepted answer to a recovery of `i` has `f`'s value. -/
theorem reply_value (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f) (b2 : Int)
    (ih : ∀ (l : MachineRef) (k : tKey) (d : tAc), is_Replica l g → k.cid = i → k.bal < b2 →
      (g.machines l).fields.Replica_ac.get k = some d → Same f.cmd f.deps d.cmd d.deps)
    (e : Msg E) (he : is_eRecoverOK e) (hs : sent e g) (hcid : (eRecoverOK_payload_of e).cid = i)
    (hbal : (eRecoverOK_payload_of e).ballot = b2)
    (hph : (eRecoverOK_payload_of e).phase = tPhase.Committed ∨
      (eRecoverOK_payload_of e).phase = tPhase.Accepted) :
    Same f.cmd f.deps (eRecoverOK_payload_of e).cmd (eRecoverOK_payload_of e).dep := by
  have hsh := records.recok_abal H.hrec e he hs
  obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader (eRecoverOK_payload_of e).cid
      (eRecoverOK_payload_of e).abal := ⟨_, rfl⟩
  rcases hph with hph | hph
  · have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp (hlvd ▸ reported.reply_committed_leader H.hrp e he hs hph)
    cases hgd : (g.machines lv).fields.Replica_ac.get
        { cid := (eRecoverOK_payload_of e).cid, bal := (eRecoverOK_payload_of e).abal } with
    | some d' =>
      have hv := reported.reply_committed_slow H.hrp e he ⟨lv⟩ hlv d' hs hph hgd
      have hvd := reported.reply_committed_slow_deps H.hrp e he ⟨lv⟩ hlv d' hs hph hgd
      exact (ih lv _ d' hlv hcid (by show (eRecoverOK_payload_of e).abal < b2; omega) hgd).trans
        ⟨hv.2, hvd⟩
    | none =>
      obtain ⟨h0, hmem⟩ := reported.reply_committed_fast_known H.hrp e he ⟨lv⟩ hlv hs hph
        hlvd (not_mem_of_get_none hgd)
      obtain ⟨fx, hfx⟩ := get_of_mem hmem
      have hv := reported.reply_committed_fast H.hrp e he ⟨lv⟩ hlv fx hs hph
        (not_mem_of_get_none hgd) h0 hfx
      have hvd := reported.reply_committed_fast_deps H.hrp e he ⟨lv⟩ hlv fx hs hph
        (not_mem_of_get_none hgd) h0 hfx
      -- the fast path's record is `f`
      have ho1 : lv = (eRecoverOK_payload_of e).cid.rep :=
        owners.pa_owner H.ho ⟨lv⟩ hlv _ hmem
      have ho2 : l0 = i.rep := owners.pa_owner H.ho ⟨l0⟩ hl0 i (mem_of_get hf)
      rw [hcid] at hfx ho1
      rw [ho1, ← ho2, hf] at hfx
      cases hfx
      exact ⟨hv.2, hvd⟩
  · have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp (hlvd ▸ accepted.reply_accepted_leader H.hacc e he hs hph)
    have hmem := accepted.reply_accepted_proposed H.hacc e he ⟨lv⟩ hlv hs hph hlvd
    obtain ⟨d', hgd⟩ := get_of_mem hmem
    have hv := accepted.reply_accepted_value H.hacc e he ⟨lv⟩ hlv d' hs hph hgd
    have hvd := accepted.reply_accepted_deps H.hacc e he ⟨lv⟩ hlv d' hs hph hgd
    exact (ih lv _ d' hlv hcid (by show (eRecoverOK_payload_of e).abal < b2; omega) hgd).trans
      ⟨hv, hvd⟩

/-- No answer counted by a recovery without a committed or accepted answer at `bmax` is
of a committed or accepted record. -/
theorem none_decided (g : GW) (H : Inv g) (l2 : MachineRef) (hl2 : is_Replica l2 g)
    (k2 : tKey) (a : tRc) (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a)
    (hcom : a.com = false) (hacc : a.acc = false)
    (e : Msg E) (he : is_eRecoverOK e) (hs : sent e g)
    (hsnd : (eRecoverOK_payload_of e).sender ∈ a.acks)
    (hcid : (eRecoverOK_payload_of e).cid = k2.cid)
    (hbal : (eRecoverOK_payload_of e).ballot = k2.bal) :
    (eRecoverOK_payload_of e).phase ≠ tPhase.Committed ∧
      (eRecoverOK_payload_of e).phase ≠ tPhase.Accepted := by
  have hb0 : a.bmax = 0 := by
    apply Classical.byContradiction
    intro h
    have := recovery.rc_top H.hrcv ⟨l2⟩ hl2 k2 a hrc h hcom
    rw [hacc] at this; cases this
  have hle := recovery.rc_bmax H.hrcv ⟨l2⟩ hl2 k2 a e he hrc hs hsnd hcid hbal
  have hsh := records.recok_abal H.hrec e he hs
  have hfl := recovery.rc_flags H.hrcv ⟨l2⟩ hl2 k2 a e he hrc hs hsnd hcid hbal (by omega)
  constructor
  · intro h; have := hfl.1 h; rw [hcom] at this; cases this
  · intro h; have := hfl.2 h; rw [hacc] at this; cases this

/-- A fast voter of `i` that such a recovery counted is in `R_max`. -/
theorem voters_in_pre (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a) (hk2 : k2.cid = i)
    (hcom : a.com = false) (hacc : a.acc = false)
    (y : MachineRef) (hy1 : y ∈ f.eqs) (hy2 : y ∈ a.acks) : y ∈ a.pre := by
  obtain ⟨p, hp, hsp, hsndp, hcidp, hdp⟩ := voter_reply g H l0 hl0 i f hf y hy1
  obtain ⟨e, he, hs, hsnd, hcid, hbal⟩ := witnesses.rc_replied H.hw ⟨l2⟩ hl2 k2 a y hrc hy2
  have hni := promises.promise_voted H.hpm e he p hp hs hsp (hsnd.trans hsndp.symm)
    (hcid.trans (hk2.trans hcidp.symm))
  have hpd := promises.promise_voted_deps H.hpm e he p hp hs hsp (hsnd.trans hsndp.symm)
    (hcid.trans (hk2.trans hcidp.symm))
  obtain ⟨hnc, hna⟩ := none_decided g H l2 hl2 k2 a hrc hcom hacc e he hs
    (by rw [hsnd]; exact hy2) hcid hbal
  have hph : (eRecoverOK_payload_of e).phase = tPhase.PreAccepted := by
    cases h : (eRecoverOK_payload_of e).phase with
    | Initial => exact absurd h hni
    | PreAccepted => rfl
    | Accepted => exact absurd h hna
    | Committed => exact absurd h hnc
  have hval := prereplies.recok_pre_value H.hprr e he ⟨l0⟩ hl0 f hs hph
    (by rw [hcid, hk2]; exact hf)
  have hvald := prereplies.recok_pre_deps H.hprr e he ⟨l0⟩ hl0 f hs hph
    (by rw [hcid, hk2]; exact hf)
  apply Classical.byContradiction
  intro hnp
  refine recovery.rc_not_pre H.hrcv ⟨l2⟩ hl2 k2 a e he hrc hs (by rw [hsnd]; exact hy2)
    (by rw [hsnd]; exact hnp) hcid hbal ⟨hph, ?_⟩
  intro z
  rw [hpd hph z, hdp z, hvald z]

/-- Invariant 7 of the paper. -/
theorem fast_core (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int))
    (hL : ∀ (e : Msg E), is_eRecoverOK e → sent e g → (eRecoverOK_payload_of e).sender = l0 →
      (eRecoverOK_payload_of e).cid = i →
      (eRecoverOK_payload_of e).phase ≠ tPhase.Initial ∧
        (eRecoverOK_payload_of e).phase ≠ tPhase.PreAccepted)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a)
    (hq2 : qsize ≤ (a.acks.card : Int)) (hk2 : k2.cid = i)
    (ih : ∀ (l : MachineRef) (k : tKey) (d : tAc), is_Replica l g → k.cid = i →
      k.bal < k2.bal → (g.machines l).fields.Replica_ac.get k = some d →
      Same f.cmd f.deps d.cmd d.deps) :
    ((a.com = true ∨ a.acc = true) → Same f.cmd f.deps a.vcmd a.vdeps) ∧
    (a.com = false → a.acc = false →
      a.lead = false ∧ a.pany = true ∧ (a.pre.card : Int) ≥ (a.acks.card : Int) - fastFail ∧
      Same f.cmd f.deps a.pcmd a.pdeps) := by
  have ho : l0 = i.rep := owners.pa_owner H.ho ⟨l0⟩ hl0 i (mem_of_get hf)
  constructor
  · intro hca
    have hvm := recovery.rc_vfrom H.hrcv ⟨l2⟩ hl2 k2 a hrc hca
    obtain ⟨e3, he3, hs3, hsnd3, hin3, hb3⟩ :=
      witnesses.rc_replied H.hw ⟨l2⟩ hl2 k2 a a.vfrom hrc hvm
    obtain ⟨-, hc3, hcom3, hacc3⟩ :=
      recovery.rc_v H.hrcv ⟨l2⟩ hl2 k2 a e3 he3 hrc hca hs3 hsnd3 hin3 hb3
    have hd3 := recovery.rc_v_deps H.hrcv ⟨l2⟩ hl2 k2 a e3 he3 hrc hca hs3 hsnd3 hin3 hb3
    have hph : (eRecoverOK_payload_of e3).phase = tPhase.Committed ∨
        (eRecoverOK_payload_of e3).phase = tPhase.Accepted := by
      cases hc : a.com with
      | true => exact Or.inl (hcom3 hc)
      | false => exact Or.inr (hacc3 hc)
    exact (reply_value g H l0 hl0 i f hf k2.bal ih e3 he3 hs3 (hin3.trans hk2) hb3 hph).trans
      ⟨hc3, hd3⟩
  · intro hcom hacc
    -- the initial coordinator did not answer
    have hlead : a.lead = false := by
      cases hl : a.lead with
      | false => rfl
      | true =>
        exfalso
        have hm := recovery.rc_lead H.hrcv ⟨l2⟩ hl2 k2 a hrc hl
        rw [hk2, ← ho] at hm
        obtain ⟨e, he, hs, hsnd, hcid, hbal⟩ :=
          witnesses.rc_replied H.hw ⟨l2⟩ hl2 k2 a l0 hrc hm
        obtain ⟨h1, h2⟩ := hL e he hs hsnd (hcid.trans hk2)
        obtain ⟨h3, h4⟩ := none_decided g H l2 hl2 k2 a hrc hcom hacc e he hs
          (by rw [hsnd]; exact hm) hcid hbal
        cases h : (eRecoverOK_payload_of e).phase with
        | Initial => exact h1 h
        | PreAccepted => exact h2 h
        | Accepted => exact h4 h
        | Committed => exact h3 h
    -- the fast voters among the answers are in `R_max`
    have hsub1 : ∀ y, y ∈ f.eqs → y ∈ replicas := fun y hy =>
      senders.pa_acks H.hsd ⟨l0⟩ hl0 i f y hf (phase1.eqs_acks H.hph ⟨l0⟩ hl0 i f y hf hy)
    have hsub2 : ∀ y, y ∈ a.acks → y ∈ replicas := fun y hy =>
      senders.rc_acks H.hsd ⟨l2⟩ hl2 k2 a y hrc hy
    have hcard := card_inter_ge hsub1 hsub2
      (fun y h1 h2 => voters_in_pre g H l0 hl0 i f hf l2 hl2 k2 a hrc hk2 hcom hacc y h1 h2)
    have hb := sizes.bounds H.hsz
    have hpre : (a.pre.card : Int) ≥ (a.acks.card : Int) - fastFail := by
      unfold fsize at hF; omega
    have hpany : a.pany = true := by
      have hpos : 0 < a.pre.card := by unfold qsize at hq2; omega
      obtain ⟨y, hy⟩ := List.exists_mem_of_length_pos hpos
      exact recovery.rc_pany H.hrcv ⟨l2⟩ hl2 k2 a y hrc ((mem_support_iff a.pre y).mp hy)
    have hcand := candidates.rc_cand H.hcnd ⟨l2⟩ hl2 ⟨l0⟩ hl0 k2 a f hrc hpany
      (by rw [hk2]; exact hf)
    have hcandd := candidates.rc_cand_deps H.hcnd ⟨l2⟩ hl2 ⟨l0⟩ hl0 k2 a f hrc hpany
      (by rw [hk2]; exact hf)
    exact ⟨hlead, hpany, hpre, hcand.symm, fun z => (hcandd z).symm⟩

/-! ### What the validation of `i` cannot find -/

/-- An entry of `I`: its command is another one, outside `i`'s initial dependencies. -/
theorem inv_entry (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a) (hk2 : k2.cid = i)
    (y : tInv) (hy : y ∈ a.inv) :
    ∃ ev, is_eValidateOK ev ∧ sent ev g ∧ (eValidateOK_payload_of ev).cid = i ∧
      y ∈ (eValidateOK_payload_of ev).inv ∧ y.cid ≠ i ∧ ¬ y.cid ∈ f.deps := by
  obtain ⟨ev, hev, hsv, hcid, -, hin⟩ := witnesses.inv_from H.hw ⟨l2⟩ hl2 k2 a y hrc hy
  have hci : (eValidateOK_payload_of ev).cid = i := hcid.trans hk2
  refine ⟨ev, hev, hsv, hci, hin, ?_, ?_⟩
  · have := entries.entry_ne H.hen ev hev y hsv hin
    rw [hci] at this; exact this
  · exact entries.entry_out H.hen ev hev y ⟨l0⟩ hl0 f hsv hin (by rw [hci]; exact hf)

/-- Line 65, first disjunct: no entry is of a committed command. -/
theorem inv_com_blocked (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int))
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a) (hk2 : k2.cid = i)
    (y : tInv) (hy : y ∈ a.inv) (hcom : y.com = true) : False := by
  obtain ⟨ev, hev, hsv, hci, hin, hne, hx⟩ := inv_entry g H l0 hl0 i f hf l2 hl2 k2 a hrc hk2 y hy
  have hf' : (g.machines l0).fields.Replica_pa.get (eValidateOK_payload_of ev).cid = some f := by
    rw [hci]; exact hf
  obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader y.cid y.bal := ⟨_, rfl⟩
  have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp (hlvd ▸ com_entries.entry_com_leader H.hce ev hev y hsv hin hcom)
  refine origin_blocked g H l0 hl0 i f hf hF y.cid y.bal hne hx lv hlv ?_ ?_ ?_
  · intro d hd
    have h1 := com_entries.entry_com_slow H.hce ev hev y ⟨lv⟩ hlv d hsv hin hcom hd
    have h3 := com_entries.entry_com_slow_deps H.hce ev hev y ⟨lv⟩ hlv d hsv hin hcom hd
    have h2 := com_entries.entry_com_conf H.hce ev hev y ⟨lv⟩ hlv ⟨l0⟩ hl0 d f hsv hin hcom hd hf'
    rw [hci] at h3
    exact ⟨h1.2, h3, h2⟩
  · intro hn
    exact (com_entries.entry_com_fast_known H.hce ev hev y ⟨lv⟩ hlv hsv hin hcom hlvd hn).2
  · intro fx hn hfx
    have h0 := (com_entries.entry_com_fast_known H.hce ev hev y ⟨lv⟩ hlv hsv hin hcom hlvd hn).1
    have h1 := com_entries.entry_com_fast H.hce ev hev y ⟨lv⟩ hlv fx hsv hin hcom hn h0 hfx
    have h3 := com_entries.entry_com_fast_deps H.hce ev hev y ⟨lv⟩ hlv fx hsv hin hcom hn h0 hfx
    have h2 := com_entries.entry_com_fconf H.hce ev hev y ⟨lv⟩ hlv ⟨l0⟩ hl0 fx f hsv hin hcom hn h0
      hfx hf'
    rw [hci] at h3
    exact ⟨h1, h3, h2⟩

/-- An entry that is not of a committed command is of a rival. -/
theorem inv_rival (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a) (hk2 : k2.cid = i)
    (y : tInv) (hy : y ∈ a.inv) (hcom : y.com = false) :
    y.cid ≠ i ∧ ¬ y.cid ∈ f.deps ∧ is_Replica y.cid.rep g ∧
      ∃ fx, (g.machines y.cid.rep).fields.Replica_pa.get y.cid = some fx ∧
        conflicts f.cmd fx.cmd = true ∧ ¬ i ∈ fx.deps := by
  obtain ⟨ev, hev, hsv, hci, hin, hne, hx⟩ := inv_entry g H l0 hl0 i f hf l2 hl2 k2 a hrc hk2 y hy
  have hf' : (g.machines l0).fields.Replica_pa.get (eValidateOK_payload_of ev).cid = some f := by
    rw [hci]; exact hf
  have hlx : is_Replica y.cid.rep g :=
    (config.replicas_kind H.hc _).mp (entries.entry_rep H.hen ev hev y hsv hin hcom)
  obtain ⟨fx, hfx⟩ :=
    get_of_mem (entries.entry_sub H.hen ev hev y ⟨y.cid.rep⟩ hlx hsv hin hcom rfl)
  have hr := entries.entry_rival H.hen ev hev y ⟨y.cid.rep⟩ hlx ⟨l0⟩ hl0 fx f hsv hin hcom hfx hf'
  have hrd := entries.entry_rival_deps H.hen ev hev y ⟨y.cid.rep⟩ hlx fx hsv hin hcom hfx
  rw [hci] at hrd
  exact ⟨hne, hx, hlx, fx, hfx, hr, hrd⟩

/-- Lines 70 and 71: the command of an entry was not committed with another payload than
`Nop` and dependencies without `i`. -/
theorem inv_committed_blocked (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g)
    (i : tId) (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int))
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a) (hk2 : k2.cid = i)
    (y : tInv) (hy : y ∈ a.inv) (b : Int) (lv : MachineRef) (hlv : is_Replica lv g)
    (hslow : ∀ d, (g.machines lv).fields.Replica_ac.get { cid := y.cid, bal := b } = some d →
      d.cmd ≠ 1 ∧ ¬ i ∈ d.deps)
    (hfk : ¬ ({ cid := y.cid, bal := b } : tKey) ∈ (g.machines lv).fields.Replica_ac →
      y.cid ∈ (g.machines lv).fields.Replica_pa)
    (hfast : ∀ fx, ¬ ({ cid := y.cid, bal := b } : tKey) ∈ (g.machines lv).fields.Replica_ac →
      (g.machines lv).fields.Replica_pa.get y.cid = some fx → fx.fast = true ∧ ¬ i ∈ fx.deps) :
    False := by
  cases hcom : y.com with
  | true => exact inv_com_blocked g H l0 hl0 i f hf hF l2 hl2 k2 a hrc hk2 y hy hcom
  | false =>
    obtain ⟨hne, hx, hlx, fx0, hfx0, hconf, -⟩ :=
      inv_rival g H l0 hl0 i f hf l2 hl2 k2 a hrc hk2 y hy hcom
    refine origin_blocked g H l0 hl0 i f hf hF y.cid b hne hx lv hlv ?_ hfk ?_
    · intro d hd
      obtain ⟨h1, h2⟩ := hslow d hd
      have hv := values.ac_cvalue H.hval ⟨lv⟩ hlv ⟨y.cid.rep⟩ hlx _ d fx0 hd hfx0 h1
      exact ⟨h1, h2, by rw [hv]; exact hconf⟩
    · intro fx hn hfx
      obtain ⟨h1, h2⟩ := hfast fx hn hfx
      have ho : lv = y.cid.rep := owners.pa_owner H.ho ⟨lv⟩ hlv y.cid (mem_of_get hfx)
      rw [ho, hfx0] at hfx
      cases hfx
      exact ⟨h1, h2, hconf⟩

/-- Line 74: no command of an entry has a recovery that waits. -/
theorem inv_waiting_blocked (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g)
    (i : tId) (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int))
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a) (hk2 : k2.cid = i)
    (y : tInv) (hy : y ∈ a.inv) (r : MachineRef) (hr : is_Replica r g) (w : tWaiting)
    (hw : w ∈ (g.machines r).fields.Replica_waits) (hwc : w.cid = y.cid) : False := by
  cases hcom : y.com with
  | true => exact inv_com_blocked g H l0 hl0 i f hf hF l2 hl2 k2 a hrc hk2 y hy hcom
  | false =>
    obtain ⟨hne, hx, hlx, fx, hfx, hconf, hix⟩ :=
      inv_rival g H l0 hl0 i f hf l2 hl2 k2 a hrc hk2 y hy hcom
    obtain ⟨m, hm, hsm, hmc, hmb, -⟩ := witnesses.waits_sent H.hw ⟨r⟩ hr w hw
    obtain ⟨lw, hlwd⟩ : ∃ lw, lw = leader (eWaiting_payload_of m).cid
        (eWaiting_payload_of m).ballot := ⟨_, rfl⟩
    have hlw : is_Replica lw g := (config.replicas_kind H.hc _).mp (hlwd ▸ waiting.waiting_leader H.hwt m hm hsm)
    obtain ⟨ax, hax⟩ := get_of_mem (waiting.waiting_started H.hwt m hm ⟨lw⟩ hlw hsm hlwd)
    obtain ⟨-, -, -, -, hpre, hq, -⟩ := waiting.waiting_validated H.hwt m hm ⟨lw⟩ hlw ax hsm hax
    exact rival_not_validated g H l0 hl0 i f hf hF y.cid.rep hlx y.cid fx hfx hne hconf hx hix
      lw hlw _ ax hax (hmc.trans hwc) hpre hq

/-- Line 65, second disjunct (Lemma 11 of the paper): when exactly `|Q| - e` answers are
in `R_max`, every replica outside `Q` is a fast voter of `i`, and so is the initial
coordinator of an entry's command if it is outside `Q`; but it pre-accepted its own
command without `i`. -/
theorem inv_out_blocked (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int))
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a) (hk2 : k2.cid = i)
    (hcom : a.com = false) (hacc : a.acc = false)
    (hexact : (a.pre.card : Int) = (a.acks.card : Int) - fastFail)
    (y : tInv) (hy : y ∈ a.inv) (hout : ¬ y.cid.rep ∈ a.acks) : False := by
  cases hyc : y.com with
  | true => exact inv_com_blocked g H l0 hl0 i f hf hF l2 hl2 k2 a hrc hk2 y hy hyc
  | false =>
    obtain ⟨hne, hx, hlx, fx, hfx, hconf, hix⟩ :=
      inv_rival g H l0 hl0 i f hf l2 hl2 k2 a hrc hk2 y hy hyc
    have hzr : y.cid.rep ∈ replicas := (config.replicas_kind H.hc _).mpr hlx
    -- the command's initial coordinator is a fast voter of `i`
    have hz : y.cid.rep ∈ f.eqs := by
      apply Classical.byContradiction
      intro hnz
      have hsub1 : ∀ w, w ∈ f.eqs.add y.cid.rep → w ∈ replicas := by
        intro w hw
        rcases (mem_add_iff _ _ _).mp hw with rfl | hw
        · exact hzr
        · exact senders.pa_acks H.hsd ⟨l0⟩ hl0 i f w hf
            (phase1.eqs_acks H.hph ⟨l0⟩ hl0 i f w hf hw)
      have hsub2 : ∀ w, w ∈ a.acks → w ∈ replicas := fun w hw =>
        senders.rc_acks H.hsd ⟨l2⟩ hl2 k2 a w hrc hw
      have hcard := card_inter_ge hsub1 hsub2 (p := a.pre) (by
        intro w hw1 hw2
        rcases (mem_add_iff _ _ _).mp hw1 with rfl | hw1
        · exact absurd hw2 hout
        · exact voters_in_pre g H l0 hl0 i f hf l2 hl2 k2 a hrc hk2 hcom hacc w hw1 hw2)
      rw [card_add_of_not_mem _ _ hnz] at hcard
      unfold fsize at hF
      omega
    -- and it pre-accepted its own command with the command's initial dependencies
    have hself := phase1.pa_self H.hph ⟨y.cid.rep⟩ hlx y.cid fx hfx
    obtain ⟨e2, he2, hs2, hsnd2, hcid2, hd2⟩ := voter_reply g H y.cid.rep hlx y.cid fx hfx _ hself
    have hin := voters_disjoint g H l0 hl0 i f hf y.cid.rep hlx y.cid fx hfx hne hconf hx
      y.cid.rep hz e2 he2 hs2 hsnd2 hcid2
    exact hix ((hd2 i).symm.trans hin)

/-- Lines 77 and 78: a late committed or accepted answer has `f`'s value. -/
theorem late_value (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a) (hk2 : k2.cid = i)
    (ih : ∀ (l : MachineRef) (k : tKey) (d : tAc), is_Replica l g → k.cid = i →
      k.bal < k2.bal → (g.machines l).fields.Replica_ac.get k = some d →
      Same f.cmd f.deps d.cmd d.deps)
    (hl : a.late = true)
    (hph : a.lphase = tPhase.Committed ∨ a.lphase = tPhase.Accepted) :
    Same f.cmd f.deps a.lcmd a.ldeps := by
  obtain ⟨e, he, hs, hsnd, hcid, hbal⟩ := witnesses.rc_lfrom H.hw ⟨l2⟩ hl2 k2 a hrc hl
  obtain ⟨hp, hc3⟩ := recovery.rc_l H.hrcv ⟨l2⟩ hl2 k2 a e he hrc hl hs hsnd hcid hbal
  have hd3 := recovery.rc_l_deps H.hrcv ⟨l2⟩ hl2 k2 a e he hrc hl hs hsnd hcid hbal
  exact (reply_value g H l0 hl0 i f hf k2.bal ih e he hs (hcid.trans hk2) hbal
    (by rw [hp]; exact hph)).trans ⟨hc3, hd3⟩

/-- Line 79: the late answer of the initial coordinator is of an accepted or committed
record. -/
theorem late_lead_blocked (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g)
    (i : tId) (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hL : ∀ (e : Msg E), is_eRecoverOK e → sent e g → (eRecoverOK_payload_of e).sender = l0 →
      (eRecoverOK_payload_of e).cid = i →
      (eRecoverOK_payload_of e).phase ≠ tPhase.Initial ∧
        (eRecoverOK_payload_of e).phase ≠ tPhase.PreAccepted)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a) (hk2 : k2.cid = i)
    (hl : a.late = true) (hnc : a.lphase ≠ tPhase.Committed) (hna : a.lphase ≠ tPhase.Accepted) :
    False := by
  have ho : l0 = i.rep := owners.pa_owner H.ho ⟨l0⟩ hl0 i (mem_of_get hf)
  have hfrom := recovery.rc_llead H.hrcv ⟨l2⟩ hl2 k2 a hrc hl hnc hna
  rw [hk2, ← ho] at hfrom
  obtain ⟨e, he, hs, hsnd, hcid, hbal⟩ := witnesses.rc_lfrom H.hw ⟨l2⟩ hl2 k2 a hrc hl
  obtain ⟨hp, -⟩ := recovery.rc_l H.hrcv ⟨l2⟩ hl2 k2 a e he hrc hl hs hsnd hcid hbal
  obtain ⟨h1, h2⟩ := hL e he hs (hsnd.trans hfrom) (hcid.trans hk2)
  rw [hp] at h1 h2
  cases h : a.lphase with
  | Initial => exact h1 h
  | PreAccepted => exact h2 h
  | Accepted => exact hna h
  | Committed => exact hnc h

/-! ### Invariant 10 of the paper -/

/-- A proposal for `i` above ballot 0 has `f`'s value, when those below its ballot do. -/
theorem fast_attempt (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int))
    (hL : ∀ (e : Msg E), is_eRecoverOK e → sent e g → (eRecoverOK_payload_of e).sender = l0 →
      (eRecoverOK_payload_of e).cid = i →
      (eRecoverOK_payload_of e).phase ≠ tPhase.Initial ∧
        (eRecoverOK_payload_of e).phase ≠ tPhase.PreAccepted)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (d2 : tAc)
    (hd2 : (g.machines l2).fields.Replica_ac.get k2 = some d2) (hk2 : k2.cid = i)
    (hb : k2.bal ≠ 0)
    (ih : ∀ (l : MachineRef) (k : tKey) (d : tAc), is_Replica l g → k.cid = i →
      k.bal < k2.bal → (g.machines l).fields.Replica_ac.get k = some d →
      Same f.cmd f.deps d.cmd d.deps) :
    Same f.cmd f.deps d2.cmd d2.deps := by
  obtain ⟨a, ha⟩ := get_of_mem (owners.ac_recovery H.ho ⟨l2⟩ hl2 k2 (mem_of_get hd2) hb)
  have hst3 := stages.ac_ended H.hstg ⟨l2⟩ hl2 k2 a ha (mem_of_get hd2)
  have hq := evidence.rc_quorum H.hev ⟨l2⟩ hl2 k2 a ha (by omega)
  obtain ⟨hC1, hC2⟩ := fast_core g H l0 hl0 i f hf hF hL l2 hl2 k2 a ha hq hk2 ih
  have hrange := evidence.out_range H.hev ⟨l2⟩ hl2 k2 a ha hst3
  have past57 : a.out ≠ 54 → a.out ≠ 55 → a.out ≠ 56 → a.out ≠ 80 →
      a.com = false ∧ a.acc = false := fun h1 h2 h3 h4 =>
    let h := evidence.out_val H.hev ⟨l2⟩ hl2 k2 a ha hst3 h1 h2 h3 h4
    ⟨h.1, h.2.1⟩
  rcases hrange with h | h | h | h | h | h | h | h | h | h | h | h | h
  · obtain ⟨hc, -, h1⟩ := outcomes.out_54 H.hout ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    have h2 := outcomes.out_54_deps H.hout ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    exact (hC1 (Or.inl hc)).trans ⟨h1.symm, fun x => (h2 x).symm⟩
  · obtain ⟨-, hc, h1⟩ := outcomes.out_55 H.hout ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    have h2 := outcomes.out_55_deps H.hout ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    exact (hC1 (Or.inr hc)).trans ⟨h1.symm, fun x => (h2 x).symm⟩
  · exfalso
    obtain ⟨h1, h2, h3, -⟩ := outcomes.out_56 H.hout ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    have := (hC2 h1 h2).1
    rw [h3] at this; cases this
  · obtain ⟨h1, h2⟩ := past57 (by omega) (by omega) (by omega) (by omega)
    have h3 := validated.out_64 H.hvd ⟨l2⟩ hl2 k2 a d2 ha hd2 (Or.inl h)
    have h4 := validated.out_64_deps H.hvd ⟨l2⟩ hl2 k2 a d2 ha hd2 (Or.inl h)
    exact (hC2 h1 h2).2.2.2.trans ⟨h3.symm, fun x => (h4 x).symm⟩
  · exfalso
    obtain ⟨y, hy, hyc⟩ := anyCom_spec a.inv (validated.out_65 H.hvd ⟨l2⟩ hl2 k2 a d2 ha hd2 h).1
    exact inv_com_blocked g H l0 hl0 i f hf hF l2 hl2 k2 a ha hk2 y hy hyc
  · exfalso
    obtain ⟨h1, h2⟩ := past57 (by omega) (by omega) (by omega) (by omega)
    obtain ⟨h3, h4, -⟩ := validated.out_66 H.hvd ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    obtain ⟨y, hy, hyo⟩ := anyOut_spec a.inv a.acks h4
    exact inv_out_blocked g H l0 hl0 i f hf hF l2 hl2 k2 a ha hk2 h1 h2 h3 y hy hyo
  · exfalso
    have hw := (validated.out_71 H.hvd ⟨l2⟩ hl2 k2 a d2 ha hd2 h).1
    obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader a.wit.cid a.wbal := ⟨_, rfl⟩
    have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp (hlvd ▸ invalidated.out_71_leader H.hivd ⟨l2⟩ hl2 k2 a ha h)
    refine inv_committed_blocked g H l0 hl0 i f hf hF l2 hl2 k2 a ha hk2 a.wit hw a.wbal lv hlv
      ?_ ?_ ?_
    · intro d hd
      have h1 := invalidated.out_71_slow H.hivd ⟨l2⟩ hl2 ⟨lv⟩ hlv k2 a d ha h hd
      have h2 := invalidated.out_71_slow_deps H.hivd ⟨l2⟩ hl2 ⟨lv⟩ hlv k2 a d ha h hd
      rw [hk2] at h2
      exact ⟨h1.2, h2⟩
    · intro hn
      exact (invalidated.out_71_fast_known H.hivd ⟨l2⟩ hl2 ⟨lv⟩ hlv k2 a ha h hlvd hn).2
    · intro fx hn hfx
      have h0 := (invalidated.out_71_fast_known H.hivd ⟨l2⟩ hl2 ⟨lv⟩ hlv k2 a ha h hlvd hn).1
      have h1 := invalidated.out_71_fast H.hivd ⟨l2⟩ hl2 ⟨lv⟩ hlv k2 a fx ha h hn h0 hfx
      have h2 := invalidated.out_71_fast_deps H.hivd ⟨l2⟩ hl2 ⟨lv⟩ hlv k2 a fx ha h hn h0 hfx
      rw [hk2] at h2
      exact ⟨h1, h2⟩
  · obtain ⟨h1, h2⟩ := past57 (by omega) (by omega) (by omega) (by omega)
    have h3 := validated.out_64 H.hvd ⟨l2⟩ hl2 k2 a d2 ha hd2 (Or.inr h)
    have h4 := validated.out_64_deps H.hvd ⟨l2⟩ hl2 k2 a d2 ha hd2 (Or.inr h)
    exact (hC2 h1 h2).2.2.2.trans ⟨h3.symm, fun x => (h4 x).symm⟩
  · exfalso
    obtain ⟨h1, h2, h3, -⟩ := validated.out_75 H.hvd ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    exact inv_waiting_blocked g H l0 hl0 i f hf hF l2 hl2 k2 a ha hk2 a.wit h1 l2 hl2 a.wwit h2 h3
  · obtain ⟨hl, hp, -, h1⟩ := belated.out_77 H.hbl ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    have h2 := belated.out_77_deps H.hbl ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    exact (late_value g H l0 hl0 i f hf l2 hl2 k2 a ha hk2 ih hl (Or.inl hp)).trans
      ⟨h1.symm, fun x => (h2 x).symm⟩
  · obtain ⟨hl, hp, h1⟩ := belated.out_78 H.hbl ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    have h2 := belated.out_78_deps H.hbl ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    exact (late_value g H l0 hl0 i f hf l2 hl2 k2 a ha hk2 ih hl (Or.inr hp)).trans
      ⟨h1.symm, fun x => (h2 x).symm⟩
  · exfalso
    obtain ⟨hl, h1, h2, -⟩ := belated.out_79 H.hbl ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    exact late_lead_blocked g H l0 hl0 i f hf hL l2 hl2 k2 a ha hk2 hl h1 h2
  · exfalso
    obtain ⟨h1, h2, -, -, h3⟩ := outcomes.out_80 H.hout ⟨l2⟩ hl2 k2 a d2 ha hd2 h
    obtain ⟨-, h4, h5, -⟩ := hC2 h1 h2
    exact h3 ⟨h4, h5⟩

/-- Every proposal for `i` has `f`'s value, once `i` has its fast quorum and its initial
coordinator did not take the slow path. -/
theorem fast_agrees (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int))
    (hL : ∀ (e : Msg E), is_eRecoverOK e → sent e g → (eRecoverOK_payload_of e).sender = l0 →
      (eRecoverOK_payload_of e).cid = i →
      (eRecoverOK_payload_of e).phase ≠ tPhase.Initial ∧
        (eRecoverOK_payload_of e).phase ≠ tPhase.PreAccepted)
    (hns : ¬ (f.done = true ∧ f.fast = false)) :
    ∀ (l2 : MachineRef) (k2 : tKey) (d2 : tAc), is_Replica l2 g → k2.cid = i →
      (g.machines l2).fields.Replica_ac.get k2 = some d2 →
      f.cmd = d2.cmd ∧ f.deps.Equiv d2.deps := by
  intro l2 k2 d2 hl2 hk2 hd2
  suffices step : ∀ (n : Nat) (l2 : MachineRef) (k2 : tKey) (d2 : tAc), is_Replica l2 g →
      k2.cid = i → k2.bal.toNat ≤ n → (g.machines l2).fields.Replica_ac.get k2 = some d2 →
      Same f.cmd f.deps d2.cmd d2.deps from
    step _ l2 k2 d2 hl2 hk2 (Nat.le_refl _) hd2
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro l2 k2 d2 hl2 hk2 hn hd2
    have hown := (owners.ac_owner H.ho ⟨l2⟩ hl2 k2 (mem_of_get hd2)).1
    by_cases hb0 : k2.bal = 0
    · -- the slow path at ballot 0 is `l0`'s
      exfalso
      have hmem := owners.ac_start H.ho ⟨l2⟩ hl2 k2 (mem_of_get hd2) hb0
      have ho2 : l2 = k2.cid.rep := owners.pa_owner H.ho ⟨l2⟩ hl2 k2.cid hmem
      have ho : l0 = i.rep := owners.pa_owner H.ho ⟨l0⟩ hl0 i (mem_of_get hf)
      have hk : k2 = { cid := i, bal := 0 } := by rw [← hk2, ← hb0]
      rw [hk2, ← ho] at ho2
      rw [ho2, hk] at hd2
      exact hns (stages.slow_started H.hstg ⟨l0⟩ hl0 i f hf (mem_of_get hd2))
    · exact fast_attempt g H l0 hl0 i f hf hF hL l2 hl2 k2 d2 hd2 hk2 hb0
        (fun l k d hl hk hlt hd => ih k.bal.toNat (by omega) l k d hl hk (Nat.le_refl _) hd)

/-! ## Decided values

A proposal is decided once a quorum accepted it, or when its coordinator copied it from a
committed answer. `done_root` traces a decided proposal back to one a quorum accepted, or
to the fast path. -/

theorem done_root (g : GW) (H : Inv g) :
    ∀ (n : Nat) (l1 : MachineRef) (k1 : tKey) (a1 : tAc), is_Replica l1 g →
      (g.machines l1).fields.Replica_ac.get k1 = some a1 → a1.done = true →
      k1.bal.toNat ≤ n →
      (∃ (l0 : MachineRef) (k0 : tKey) (d0 : tAc), is_Replica l0 g ∧
        (g.machines l0).fields.Replica_ac.get k0 = some d0 ∧ d0.done = true ∧
        k0.cid = k1.cid ∧ k0.bal ≤ k1.bal ∧ qsize ≤ (d0.acks.card : Int) ∧
        Same d0.cmd d0.deps a1.cmd a1.deps) ∨
      (∃ (l0 : MachineRef) (f : tPa), is_Replica l0 g ∧
        (g.machines l0).fields.Replica_pa.get k1.cid = some f ∧ f.fast = true ∧
        Same f.cmd f.deps a1.cmd a1.deps) := by
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro l1 k1 a1 hl1 ha1 hdone hn
    have hown := (owners.ac_owner H.ho ⟨l1⟩ hl1 k1 (mem_of_get ha1)).1
    by_cases hb0 : k1.bal = 0
    · exact Or.inl ⟨l1, k1, a1, hl1, ha1, hdone, rfl, Int.le_refl _,
        evidence.done_slow H.hev ⟨l1⟩ hl1 k1 a1 ha1 hdone hb0, Same.rfl⟩
    · obtain ⟨a, ha⟩ := get_of_mem (owners.ac_recovery H.ho ⟨l1⟩ hl1 k1 (mem_of_get ha1) hb0)
      -- a committed answer: an earlier decided proposal, or the fast path
      have below : ∀ (e : Msg E), is_eRecoverOK e → sent e g →
          (eRecoverOK_payload_of e).cid = k1.cid → (eRecoverOK_payload_of e).ballot = k1.bal →
          (eRecoverOK_payload_of e).phase = tPhase.Committed →
          (eRecoverOK_payload_of e).cmd = a1.cmd → (eRecoverOK_payload_of e).dep.Equiv a1.deps →
          (∃ (l0 : MachineRef) (k0 : tKey) (d0 : tAc), is_Replica l0 g ∧
            (g.machines l0).fields.Replica_ac.get k0 = some d0 ∧ d0.done = true ∧
            k0.cid = k1.cid ∧ k0.bal ≤ k1.bal ∧ qsize ≤ (d0.acks.card : Int) ∧
            Same d0.cmd d0.deps a1.cmd a1.deps) ∨
          (∃ (l0 : MachineRef) (f : tPa), is_Replica l0 g ∧
            (g.machines l0).fields.Replica_pa.get k1.cid = some f ∧ f.fast = true ∧
            Same f.cmd f.deps a1.cmd a1.deps) := by
        intro e he hs hcid hbal hph hcmd hdep
        have hsh := records.recok_abal H.hrec e he hs
        obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader (eRecoverOK_payload_of e).cid
            (eRecoverOK_payload_of e).abal := ⟨_, rfl⟩
        have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp (hlvd ▸ reported.reply_committed_leader H.hrp e he hs hph)
        cases hgd : (g.machines lv).fields.Replica_ac.get
            { cid := (eRecoverOK_payload_of e).cid, bal := (eRecoverOK_payload_of e).abal } with
        | some d' =>
          have hv := reported.reply_committed_slow H.hrp e he ⟨lv⟩ hlv d' hs hph hgd
          have hvd := reported.reply_committed_slow_deps H.hrp e he ⟨lv⟩ hlv d' hs hph hgd
          have hsame : Same d'.cmd d'.deps a1.cmd a1.deps :=
            ⟨hv.2.trans hcmd, fun x => (hvd x).trans (hdep x)⟩
          rcases ih (eRecoverOK_payload_of e).abal.toNat (by omega) lv _ d' hlv hgd hv.1
              (Nat.le_refl _) with ⟨l0, k0, d0, h1, h2, h3, h4, h5, h6, h7⟩ | ⟨l0, f, h1, h2, h3, h4⟩
          · exact Or.inl ⟨l0, k0, d0, h1, h2, h3, h4.trans hcid,
              by have : k0.bal ≤ (eRecoverOK_payload_of e).abal := h5
                 omega, h6, h7.trans hsame⟩
          · exact Or.inr ⟨l0, f, h1, by rw [← hcid]; exact h2, h3, h4.trans hsame⟩
        | none =>
          obtain ⟨h0, hmem⟩ := reported.reply_committed_fast_known H.hrp e he ⟨lv⟩ hlv hs hph
            hlvd (not_mem_of_get_none hgd)
          obtain ⟨fx, hfx⟩ := get_of_mem hmem
          have hv := reported.reply_committed_fast H.hrp e he ⟨lv⟩ hlv fx hs hph
            (not_mem_of_get_none hgd) h0 hfx
          have hvd := reported.reply_committed_fast_deps H.hrp e he ⟨lv⟩ hlv fx hs hph
            (not_mem_of_get_none hgd) h0 hfx
          exact Or.inr ⟨lv, fx, hlv, by rw [← hcid]; exact hfx, hv.1,
            ⟨hv.2.trans hcmd, fun x => (hvd x).trans (hdep x)⟩⟩
      by_cases h54 : a.out = 54
      · obtain ⟨hc, -, h1⟩ := outcomes.out_54 H.hout ⟨l1⟩ hl1 k1 a a1 ha ha1 h54
        have h2 := outcomes.out_54_deps H.hout ⟨l1⟩ hl1 k1 a a1 ha ha1 h54
        have hvm := recovery.rc_vfrom H.hrcv ⟨l1⟩ hl1 k1 a ha (Or.inl hc)
        obtain ⟨e3, he3, hs3, hsnd3, hin3, hb3⟩ :=
          witnesses.rc_replied H.hw ⟨l1⟩ hl1 k1 a a.vfrom ha hvm
        obtain ⟨-, hc3, hcom3, -⟩ :=
          recovery.rc_v H.hrcv ⟨l1⟩ hl1 k1 a e3 he3 ha (Or.inl hc) hs3 hsnd3 hin3 hb3
        have hd3 := recovery.rc_v_deps H.hrcv ⟨l1⟩ hl1 k1 a e3 he3 ha (Or.inl hc) hs3 hsnd3 hin3 hb3
        exact below e3 he3 hs3 hin3 hb3 (hcom3 hc) (hc3.trans h1.symm)
          (fun y => (hd3 y).trans (h2 y).symm)
      by_cases h77 : a.out = 77
      · obtain ⟨hl, hp, -, h1⟩ := belated.out_77 H.hbl ⟨l1⟩ hl1 k1 a a1 ha ha1 h77
        have h2 := belated.out_77_deps H.hbl ⟨l1⟩ hl1 k1 a a1 ha ha1 h77
        obtain ⟨e, he, hs, hsnd, hcid, hbal⟩ := witnesses.rc_lfrom H.hw ⟨l1⟩ hl1 k1 a ha hl
        obtain ⟨hp', hc3⟩ := recovery.rc_l H.hrcv ⟨l1⟩ hl1 k1 a e he ha hl hs hsnd hcid hbal
        have hd3 := recovery.rc_l_deps H.hrcv ⟨l1⟩ hl1 k1 a e he ha hl hs hsnd hcid hbal
        exact below e he hs hcid hbal (hp'.trans hp) (hc3.trans h1.symm)
          (fun y => (hd3 y).trans (h2 y).symm)
      exact Or.inl ⟨l1, k1, a1, hl1, ha1, hdone, rfl, Int.le_refl _,
        evidence.done_quorum H.hev ⟨l1⟩ hl1 k1 a1 a ha1 hdone ha h54 h77, Same.rfl⟩

/-- What a recovery that heard from a quorum holds about the value `(c, D)`: the answer it
keeps has it; or it holds no committed or accepted answer, the initial coordinator did
not answer, and `R_max` is large enough, with the value. -/
def SafeAt (a : tRc) (c : Int) (D : PSet tId) : Prop :=
  ((a.com = true ∨ a.acc = true) → c = a.vcmd ∧ D.Equiv a.vdeps) ∧
  (a.com = false → a.acc = false →
    a.lead = false ∧ a.pany = true ∧ (a.pre.card : Int) ≥ (a.acks.card : Int) - fastFail ∧
    c = a.pcmd ∧ D.Equiv a.pdeps)

theorem SafeAt.of_same {a : tRc} {c1 c2 : Int} {D1 D2 : PSet tId} (h : SafeAt a c1 D1)
    (hs : Same c2 D2 c1 D1) : SafeAt a c2 D2 := by
  refine ⟨fun hca => ?_, fun h1 h2 => ?_⟩
  · obtain ⟨h3, h4⟩ := h.1 hca
    exact ⟨hs.1.trans h3, fun x => (hs.2 x).trans (h4 x)⟩
  · obtain ⟨h3, h4, h5, h6, h7⟩ := h.2 h1 h2
    exact ⟨h3, h4, h5, hs.1.trans h6, fun x => (hs.2 x).trans (h7 x)⟩

/-- The initial coordinator that took the fast path answers a `Recover` with an accepted
or committed record. -/
theorem fast_hL (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f) (hfast : f.fast = true) :
    ∀ (e : Msg E), is_eRecoverOK e → sent e g → (eRecoverOK_payload_of e).sender = l0 →
      (eRecoverOK_payload_of e).cid = i →
      (eRecoverOK_payload_of e).phase ≠ tPhase.Initial ∧
        (eRecoverOK_payload_of e).phase ≠ tPhase.PreAccepted :=
  fun e he hs hsnd hcid =>
    fastpath.fast_reply H.hfp e he ⟨l0⟩ hl0 f hs hsnd (by rw [hcid]; exact hf) hfast

/-- A recovery of a command that took the fast path. -/
theorem recover_fast (g : GW) (H : Inv g) (hS : safety g) (l0 : MachineRef)
    (hl0 : is_Replica l0 g) (i : tId) (f : tPa)
    (hf : (g.machines l0).fields.Replica_pa.get i = some f) (hfast : f.fast = true)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a)
    (hq2 : qsize ≤ (a.acks.card : Int)) (hk2 : k2.cid = i) : SafeAt a f.cmd f.deps :=
  fast_core g H l0 hl0 i f hf (phase1.pa_fast H.hph ⟨l0⟩ hl0 i f hf hfast)
    (fast_hL g H l0 hl0 i f hf hfast) l2 hl2 k2 a hrc hq2 hk2
    (fun l k d hl hk _ hd => safety.fast_proposed hS ⟨l0⟩ hl0 ⟨l⟩ hl i k f d hf hfast hd hk)

/-- A recovery above a decided proposal. -/
theorem recover_decided (g : GW) (H : Inv g) (hS : safety g) (l1 : MachineRef)
    (hl1 : is_Replica l1 g) (k1 : tKey) (a1 : tAc)
    (hac : (g.machines l1).fields.Replica_ac.get k1 = some a1) (hdone : a1.done = true)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a)
    (hq2 : qsize ≤ (a.acks.card : Int)) (hin : k1.cid = k2.cid) (hlt : k1.bal < k2.bal) :
    SafeAt a a1.cmd a1.deps := by
  rcases done_root g H _ l1 k1 a1 hl1 hac hdone (Nat.le_refl _) with
    ⟨l0, k0, d0, h1, h2, h3, h4, h5, h6, h7⟩ | ⟨l0, f, h1, h2, h3, h4⟩
  · obtain ⟨hca, hs⟩ := slow_core' g H.hc H.hsd H.hsz H.ho H.hrec H.hacc H.hpm H.hrcv H.hrp H.hw
      l0 h1 k0 d0 h2 h6 l2 hl2 k2 a hrc hq2 (h4.trans hin) (by omega)
      (fun l k d hl hk hlo _ hd =>
        safety.decided_proposed hS ⟨l0⟩ h1 ⟨l⟩ hl k0 k d0 d h2 h3 hd hk.symm hlo)
    have hs' : Same a1.cmd a1.deps a.vcmd a.vdeps := h7.symm.trans hs
    refine ⟨fun _ => hs', fun hc ha => ?_⟩
    rcases hca with h | h
    · rw [hc] at h; cases h
    · rw [ha] at h; cases h
  · exact (recover_fast g H hS l0 h1 k1.cid f h2 h3 l2 hl2 k2 a hrc hq2 hin.symm).of_same h4.symm

/-- Two decided proposals for a command have the same value. -/
theorem decided_agree (g : GW) (H : Inv g) (hS : safety g) (l1 : MachineRef)
    (hl1 : is_Replica l1 g) (k1 : tKey) (a1 : tAc)
    (hac1 : (g.machines l1).fields.Replica_ac.get k1 = some a1) (hd1 : a1.done = true)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a2 : tAc)
    (hac2 : (g.machines l2).fields.Replica_ac.get k2 = some a2) (hd2 : a2.done = true)
    (hin : k1.cid = k2.cid) : Same a1.cmd a1.deps a2.cmd a2.deps := by
  rcases Int.lt_trichotomy k1.bal k2.bal with h | h | h
  · exact safety.decided_proposed hS ⟨l1⟩ hl1 ⟨l2⟩ hl2 k1 k2 a1 a2 hac1 hd1 hac2 hin h
  · have hk : k1 = k2 := by
      cases k1; cases k2; simp only [tKey.mk.injEq]; exact ⟨hin, h⟩
    subst hk
    have ho1 := (owners.ac_owner H.ho ⟨l1⟩ hl1 k1 (mem_of_get hac1)).2
    have ho2 := (owners.ac_owner H.ho ⟨l2⟩ hl2 k1 (mem_of_get hac2)).2
    have : l1 = l2 := ho1.trans ho2.symm
    subst this
    rw [hac1] at hac2
    cases hac2
    exact Same.rfl
  · exact Same.symm (show Same a2.cmd a2.deps a1.cmd a1.deps from
      safety.decided_proposed hS ⟨l2⟩ hl2 ⟨l1⟩ hl1 k2 k1 a2 a1 hac2 hd2 hac1 hin.symm h)

/-- A committed record has the value of a decided proposal, or of the fast path. -/
theorem committed_agrees_decided (g : GW) (H : Inv g) (hS : safety g) (l1 : MachineRef)
    (hl1 : is_Replica l1 g) (k1 : tKey) (a1 : tAc)
    (hac1 : (g.machines l1).fields.Replica_ac.get k1 = some a1) (hd1 : a1.done = true)
    (q : MachineRef) (hq : is_Replica q g) (r2 : tRec)
    (hr2 : (g.machines q).fields.Replica_st.get k1.cid = some r2)
    (hc2 : r2.phase = tPhase.Committed) : Same a1.cmd a1.deps r2.cmd r2.dep := by
  obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader k1.cid r2.abal := ⟨_, rfl⟩
  have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp (hlvd ▸ committed.committed_leader H.hcd ⟨q⟩ hq k1.cid r2 hr2 hc2)
  cases hgd : (g.machines lv).fields.Replica_ac.get { cid := k1.cid, bal := r2.abal } with
  | some d2 =>
    have hv := committed.committed_slow H.hcd ⟨q⟩ hq ⟨lv⟩ hlv k1.cid r2 d2 hr2 hc2 hgd
    have hvd := committed.committed_slow_deps H.hcd ⟨q⟩ hq ⟨lv⟩ hlv k1.cid r2 d2 hr2 hc2 hgd
    exact (decided_agree g H hS l1 hl1 k1 a1 hac1 hd1 lv hlv _ d2 hgd hv.1 rfl).trans
      ⟨hv.2, hvd⟩
  | none =>
    obtain ⟨h0, hmem⟩ := committed.committed_fast_known H.hcd ⟨q⟩ hq ⟨lv⟩ hlv k1.cid r2 hr2 hc2
      hlvd (not_mem_of_get_none hgd)
    obtain ⟨f, hf⟩ := get_of_mem hmem
    have hv := committed.committed_fast H.hcd ⟨q⟩ hq ⟨lv⟩ hlv k1.cid r2 f hr2 hc2
      (not_mem_of_get_none hgd) h0 hf
    have hvd := committed.committed_fast_deps H.hcd ⟨q⟩ hq ⟨lv⟩ hlv k1.cid r2 f hr2 hc2
      (not_mem_of_get_none hgd) h0 hf
    have := safety.fast_proposed hS ⟨lv⟩ hlv ⟨l1⟩ hl1 k1.cid k1 f a1 hf hv.1 hac1 rfl
    exact (Same.symm ⟨this.1, this.2⟩).trans ⟨hv.2, hvd⟩

/-! ## What the steps that propose need

Each of these is about one world, before a replica's step, and is handed to the solver in
place of the invariants it follows from. -/

/-- A committed answer to a recovery of `i`: its value is that of every proposal above the
ballot it was committed at, and of every committed record. -/
theorem reply_committed_agree (g : GW) (H : Inv g) (hS : safety g) (e : Msg E)
    (he : is_eRecoverOK e) (hs : sent e g)
    (hph : (eRecoverOK_payload_of e).phase = tPhase.Committed) :
    (∀ (l2 : MachineRef) (k2 : tKey) (a2 : tAc), is_Replica l2 g →
      (g.machines l2).fields.Replica_ac.get k2 = some a2 →
      k2.cid = (eRecoverOK_payload_of e).cid → (eRecoverOK_payload_of e).abal < k2.bal →
      (eRecoverOK_payload_of e).cmd = a2.cmd ∧ (eRecoverOK_payload_of e).dep.Equiv a2.deps) ∧
    (∀ (q : MachineRef) (r2 : tRec), is_Replica q g →
      (g.machines q).fields.Replica_st.get (eRecoverOK_payload_of e).cid = some r2 →
      r2.phase = tPhase.Committed →
      r2.cmd = (eRecoverOK_payload_of e).cmd ∧ r2.dep.Equiv (eRecoverOK_payload_of e).dep) := by
  obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader (eRecoverOK_payload_of e).cid
      (eRecoverOK_payload_of e).abal := ⟨_, rfl⟩
  have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp (hlvd ▸ reported.reply_committed_leader H.hrp e he hs hph)
  cases hgd : (g.machines lv).fields.Replica_ac.get
      { cid := (eRecoverOK_payload_of e).cid, bal := (eRecoverOK_payload_of e).abal } with
  | some d0 =>
    have hv := reported.reply_committed_slow H.hrp e he ⟨lv⟩ hlv d0 hs hph hgd
    have hvd := reported.reply_committed_slow_deps H.hrp e he ⟨lv⟩ hlv d0 hs hph hgd
    have hsame : Same d0.cmd d0.deps (eRecoverOK_payload_of e).cmd (eRecoverOK_payload_of e).dep :=
      ⟨hv.2, hvd⟩
    constructor
    · intro l2 k2 a2 hl2 ha2 hk2 hlt
      exact hsame.symm.trans
        (safety.decided_proposed hS ⟨lv⟩ hlv ⟨l2⟩ hl2 _ k2 d0 a2 hgd hv.1 ha2 hk2.symm hlt)
    · intro q r2 hq hr2 hc2
      exact ((committed_agrees_decided g H hS lv hlv _ d0 hgd hv.1 q hq r2 hr2 hc2).symm.trans
        hsame)
  | none =>
    obtain ⟨h0, hmem⟩ := reported.reply_committed_fast_known H.hrp e he ⟨lv⟩ hlv hs hph
      hlvd (not_mem_of_get_none hgd)
    obtain ⟨f, hf⟩ := get_of_mem hmem
    have hv := reported.reply_committed_fast H.hrp e he ⟨lv⟩ hlv f hs hph
      (not_mem_of_get_none hgd) h0 hf
    have hvd := reported.reply_committed_fast_deps H.hrp e he ⟨lv⟩ hlv f hs hph
      (not_mem_of_get_none hgd) h0 hf
    have hsame : Same f.cmd f.deps (eRecoverOK_payload_of e).cmd (eRecoverOK_payload_of e).dep :=
      ⟨hv.2, hvd⟩
    constructor
    · intro l2 k2 a2 hl2 ha2 hk2 _
      exact hsame.symm.trans
        (safety.fast_proposed hS ⟨lv⟩ hlv ⟨l2⟩ hl2 _ k2 f a2 hf hv.1 ha2 hk2)
    · intro q r2 hq hr2 hc2
      -- the record's own origin
      obtain ⟨lw, hlwd⟩ : ∃ lw, lw = leader (eRecoverOK_payload_of e).cid r2.abal := ⟨_, rfl⟩
      have hlw : is_Replica lw g :=
        (config.replicas_kind H.hc _).mp (hlwd ▸ committed.committed_leader H.hcd ⟨q⟩ hq _ r2 hr2 hc2)
      cases hgd2 : (g.machines lw).fields.Replica_ac.get
          { cid := (eRecoverOK_payload_of e).cid, bal := r2.abal } with
      | some d2 =>
        have hv2 := committed.committed_slow H.hcd ⟨q⟩ hq ⟨lw⟩ hlw _ r2 d2 hr2 hc2 hgd2
        have hv2d := committed.committed_slow_deps H.hcd ⟨q⟩ hq ⟨lw⟩ hlw _ r2 d2 hr2 hc2 hgd2
        have := safety.fast_proposed hS ⟨lv⟩ hlv ⟨lw⟩ hlw _ _ f d2 hf hv.1 hgd2 rfl
        exact (hsame.symm.trans (Same.trans ⟨this.1, this.2⟩ ⟨hv2.2, hv2d⟩)).symm
      | none =>
        obtain ⟨-, hmem2⟩ := committed.committed_fast_known H.hcd ⟨q⟩ hq ⟨lw⟩ hlw _ r2 hr2 hc2
          hlwd (not_mem_of_get_none hgd2)
        obtain ⟨f2, hf2⟩ := get_of_mem hmem2
        have h02 := (committed.committed_fast_known H.hcd ⟨q⟩ hq ⟨lw⟩ hlw _ r2 hr2 hc2
          hlwd (not_mem_of_get_none hgd2)).1
        have hv2 := committed.committed_fast H.hcd ⟨q⟩ hq ⟨lw⟩ hlw _ r2 f2 hr2 hc2
          (not_mem_of_get_none hgd2) h02 hf2
        have hv2d := committed.committed_fast_deps H.hcd ⟨q⟩ hq ⟨lw⟩ hlw _ r2 f2 hr2 hc2
          (not_mem_of_get_none hgd2) h02 hf2
        have ho1 := owners.pa_owner H.ho ⟨lv⟩ hlv _ hmem
        have ho2 := owners.pa_owner H.ho ⟨lw⟩ hlw _ hmem2
        have : lw = lv := ho2.trans ho1.symm
        subst this
        rw [hf] at hf2
        cases hf2
        exact (hsame.symm.trans ⟨hv2.2, hv2d⟩).symm

/-- A recovery past line 57 has no decided proposal below it, unless the command took the
fast path. -/
theorem validating_root (g : GW) (H : Inv g) (hS : safety g) (l1 : MachineRef)
    (hl1 : is_Replica l1 g) (k1 : tKey) (a1 : tAc)
    (hac : (g.machines l1).fields.Replica_ac.get k1 = some a1) (hdone : a1.done = true)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a)
    (hq2 : qsize ≤ (a.acks.card : Int)) (hin : k1.cid = k2.cid) (hlt : k1.bal < k2.bal)
    (hcom : a.com = false) (hacc : a.acc = false) :
    ∃ (l0 : MachineRef) (f : tPa), is_Replica l0 g ∧
      (g.machines l0).fields.Replica_pa.get k2.cid = some f ∧ f.fast = true ∧
      Same f.cmd f.deps a1.cmd a1.deps := by
  rcases done_root g H _ l1 k1 a1 hl1 hac hdone (Nat.le_refl _) with
    ⟨l0, k0, d0, h1, h2, h3, h4, h5, h6, h7⟩ | ⟨l0, f, h1, h2, h3, h4⟩
  · exfalso
    obtain ⟨hca, -⟩ := slow_core' g H.hc H.hsd H.hsz H.ho H.hrec H.hacc H.hpm H.hrcv H.hrp H.hw
      l0 h1 k0 d0 h2 h6 l2 hl2 k2 a hrc hq2 (h4.trans hin) (by omega)
      (fun l k d hl hk hlo _ hd =>
        safety.decided_proposed hS ⟨l0⟩ h1 ⟨l⟩ hl k0 k d0 d h2 h3 hd hk.symm hlo)
    rcases hca with h | h
    · rw [hcom] at h; cases h
    · rw [hacc] at h; cases h
  · exact ⟨l0, f, h1, by rw [← hin]; exact h2, h3, h4⟩

/-- What holds of a recovery of `i` past line 57 about a decided value `(c, D)`: it is the
value the recovery validates, and no line that proposes `Nop` applies. -/
def ValidFacts (g : GW) (l2 : MachineRef) (i : tId) (a : tRc) (c : Int) (D : PSet tId) : Prop :=
  c = a.pcmd ∧ D.Equiv a.pdeps ∧ anyCom a.inv = false ∧
  ((a.pre.card : Int) = (a.acks.card : Int) - fastFail → anyOut a.inv a.acks = false) ∧
  (∀ (y : tInv) (rx : tRec), y ∈ a.inv →
    (g.machines l2).fields.Replica_st.get y.cid = some rx → rx.phase = tPhase.Committed →
    rx.cmd ≠ 1 → ¬ i ∈ rx.dep → False) ∧
  (∀ (y : tInv) (w : tWaiting), y ∈ a.inv → w ∈ (g.machines l2).fields.Replica_waits →
    w.cid = y.cid → False) ∧
  (a.late = true →
    ((a.lphase = tPhase.Committed ∨ a.lphase = tPhase.Accepted) →
      c = a.lcmd ∧ D.Equiv a.ldeps) ∧
    (a.lphase ≠ tPhase.Committed → a.lphase ≠ tPhase.Accepted → False))

theorem valid_fast (g : GW) (H : Inv g) (hS : safety g) (l0 : MachineRef)
    (hl0 : is_Replica l0 g) (i : tId) (f : tPa)
    (hf : (g.machines l0).fields.Replica_pa.get i = some f) (hfast : f.fast = true)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a) (hk2 : k2.cid = i)
    (hq2 : qsize ≤ (a.acks.card : Int)) (hcom : a.com = false) (hacc : a.acc = false) :
    ValidFacts g l2 i a f.cmd f.deps := by
  have hF := phase1.pa_fast H.hph ⟨l0⟩ hl0 i f hf hfast
  have hL := fast_hL g H l0 hl0 i f hf hfast
  have ih : ∀ (l : MachineRef) (k : tKey) (d : tAc), is_Replica l g → k.cid = i →
      k.bal < k2.bal → (g.machines l).fields.Replica_ac.get k = some d →
      Same f.cmd f.deps d.cmd d.deps :=
    fun l k d hl hk _ hd => safety.fast_proposed hS ⟨l0⟩ hl0 ⟨l⟩ hl i k f d hf hfast hd hk
  obtain ⟨-, -, -, hp1, hp2⟩ :=
    (recover_fast g H hS l0 hl0 i f hf hfast l2 hl2 k2 a hrc hq2 hk2).2 hcom hacc
  refine ⟨hp1, hp2, ?_, ?_, ?_, ?_, ?_⟩
  · cases hc : anyCom a.inv with
    | false => rfl
    | true =>
      exfalso
      obtain ⟨y, hy, hyc⟩ := anyCom_spec a.inv hc
      exact inv_com_blocked g H l0 hl0 i f hf hF l2 hl2 k2 a hrc hk2 y hy hyc
  · intro hex
    cases hc : anyOut a.inv a.acks with
    | false => rfl
    | true =>
      exfalso
      obtain ⟨y, hy, hyo⟩ := anyOut_spec a.inv a.acks hc
      exact inv_out_blocked g H l0 hl0 i f hf hF l2 hl2 k2 a hrc hk2 hcom hacc hex y hy hyo
  · intro y rx hy hrx hpc hnop hni
    obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader y.cid rx.abal := ⟨_, rfl⟩
    have hlv : is_Replica lv g :=
      (config.replicas_kind H.hc _).mp (hlvd ▸ committed.committed_leader H.hcd ⟨l2⟩ hl2 y.cid rx hrx hpc)
    refine inv_committed_blocked g H l0 hl0 i f hf hF l2 hl2 k2 a hrc hk2 y hy rx.abal lv hlv
      ?_ ?_ ?_
    · intro d hd
      have hv := committed.committed_slow H.hcd ⟨l2⟩ hl2 ⟨lv⟩ hlv y.cid rx d hrx hpc hd
      have hvd := committed.committed_slow_deps H.hcd ⟨l2⟩ hl2 ⟨lv⟩ hlv y.cid rx d hrx hpc hd
      exact ⟨by rw [hv.2]; exact hnop, fun h => hni ((hvd i).symm.trans h)⟩
    · intro hn
      exact (committed.committed_fast_known H.hcd ⟨l2⟩ hl2 ⟨lv⟩ hlv y.cid rx hrx hpc hlvd hn).2
    · intro fx hn hfx
      have h0 :=
        (committed.committed_fast_known H.hcd ⟨l2⟩ hl2 ⟨lv⟩ hlv y.cid rx hrx hpc hlvd hn).1
      have hv := committed.committed_fast H.hcd ⟨l2⟩ hl2 ⟨lv⟩ hlv y.cid rx fx hrx hpc hn h0 hfx
      have hvd := committed.committed_fast_deps H.hcd ⟨l2⟩ hl2 ⟨lv⟩ hlv y.cid rx fx hrx hpc hn h0 hfx
      exact ⟨hv.1, fun h => hni ((hvd i).symm.trans h)⟩
  · intro y w hy hw hwc
    exact inv_waiting_blocked g H l0 hl0 i f hf hF l2 hl2 k2 a hrc hk2 y hy l2 hl2 w hw hwc
  · intro hl
    refine ⟨fun hph => ?_, fun h1 h2 => ?_⟩
    · exact late_value g H l0 hl0 i f hf l2 hl2 k2 a hrc hk2 ih hl hph
    · exact late_lead_blocked g H l0 hl0 i f hf hL l2 hl2 k2 a hrc hk2 hl h1 h2

theorem ValidFacts.of_same {g : GW} {l2 : MachineRef} {i : tId} {a : tRc} {c1 c2 : Int}
    {D1 D2 : PSet tId} (h : ValidFacts g l2 i a c1 D1) (hs : Same c2 D2 c1 D1) :
    ValidFacts g l2 i a c2 D2 := by
  obtain ⟨h1, h2, h3, h4, h5, h6, h7⟩ := h
  refine ⟨hs.1.trans h1, fun x => (hs.2 x).trans (h2 x), h3, h4, h5, h6, fun hl => ?_⟩
  obtain ⟨h8, h9⟩ := h7 hl
  exact ⟨fun hph => ⟨hs.1.trans (h8 hph).1, fun x => (hs.2 x).trans ((h8 hph).2 x)⟩, h9⟩

theorem valid_decided (g : GW) (H : Inv g) (hS : safety g) (l1 : MachineRef)
    (hl1 : is_Replica l1 g) (k1 : tKey) (a1 : tAc)
    (hac : (g.machines l1).fields.Replica_ac.get k1 = some a1) (hdone : a1.done = true)
    (l2 : MachineRef) (hl2 : is_Replica l2 g) (k2 : tKey) (a : tRc)
    (hrc : (g.machines l2).fields.Replica_rc.get k2 = some a)
    (hq2 : qsize ≤ (a.acks.card : Int)) (hin : k1.cid = k2.cid) (hlt : k1.bal < k2.bal)
    (hcom : a.com = false) (hacc : a.acc = false) :
    ValidFacts g l2 k2.cid a a1.cmd a1.deps := by
  obtain ⟨l0, f, h1, h2, h3, h4⟩ :=
    validating_root g H hS l1 hl1 k1 a1 hac hdone l2 hl2 k2 a hrc hq2 hin hlt hcom hacc
  exact (valid_fast g H hS l0 h1 k2.cid f h2 h3 l2 hl2 k2 a hrc rfl hq2 hcom hacc).of_same
    h4.symm

/-! ## The steps that propose or decide

Their obligations for `safety` are proved from the lemmas above; the solver is left the
bookkeeping. -/

/-- Lines 34–36: a quorum accepted the replica's proposal. -/
theorem decide_accept_key (g : GW) (H : Inv g) (hS : safety g) (dst : MachineRef)
    (hdst : is_Replica dst g) (id : tId) (r : tRec) (a1 : tAc)
    (hr : (g.machines dst).fields.Replica_st.get id = some r)
    (ha1 : (g.machines dst).fields.Replica_ac.get { cid := id, bal := r.bal } = some a1)
    (hph : r.phase = tPhase.Accepted) (hnd : a1.done = false)
    (hq : qsize ≤ (a1.acks.card : Int)) :
    (∀ (l2 : MachineRef) (k2 : tKey) (a2 : tAc), is_Replica l2 g →
      (g.machines l2).fields.Replica_ac.get k2 = some a2 → k2.cid = id → r.bal < k2.bal →
      a1.cmd = a2.cmd ∧ a1.deps.Equiv a2.deps) ∧
    (∀ (q : MachineRef) (r2 : tRec), is_Replica q g →
      (g.machines q).fields.Replica_st.get id = some r2 → r2.phase = tPhase.Committed →
      r2.cmd = r.cmd ∧ r2.dep.Equiv r.dep) := by
  have hagree := commit_agrees g H.hc H.hsd H.hsz H.ho H.hstg H.hrec H.hacc H.hpm H.hrcv H.hrp H.hev H.hout H.hw
    dst hdst _ a1 ha1 hq
  -- the replica's record has what it proposed
  have hown := votes.own_vote H.hvt ⟨dst⟩ hdst { cid := id, bal := r.bal } r (mem_of_get ha1)
    hr rfl
  have hval := accepted.accepted_value H.hacc ⟨dst⟩ hdst ⟨dst⟩ hdst id r a1 hr hph
    (by rw [hown.1]; exact ha1)
  have hvald := accepted.accepted_deps H.hacc ⟨dst⟩ hdst ⟨dst⟩ hdst id r a1 hr hph
    (by rw [hown.1]; exact ha1)
  refine ⟨fun l2 k2 a2 hl2 ha2 hk2 hlt => hagree l2 k2 a2 hl2 hk2 hlt ha2, ?_⟩
  intro q r2 hq2 hr2 hc2
  obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader id r2.abal := ⟨_, rfl⟩
  have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp (hlvd ▸ committed.committed_leader H.hcd ⟨q⟩ hq2 id r2 hr2 hc2)
  have hsame : Same a1.cmd a1.deps r2.cmd r2.dep := by
    cases hgd : (g.machines lv).fields.Replica_ac.get { cid := id, bal := r2.abal } with
    | some d2 =>
      have hv := committed.committed_slow H.hcd ⟨q⟩ hq2 ⟨lv⟩ hlv id r2 d2 hr2 hc2 hgd
      have hvd := committed.committed_slow_deps H.hcd ⟨q⟩ hq2 ⟨lv⟩ hlv id r2 d2 hr2 hc2 hgd
      refine Same.trans ?_ ⟨hv.2, hvd⟩
      rcases Int.lt_trichotomy r2.abal r.bal with h | h | h
      · exact Same.symm (safety.decided_proposed hS ⟨lv⟩ hlv ⟨dst⟩ hdst _ _ d2 a1 hgd hv.1 ha1
          rfl h)
      · -- the same proposal, which is not decided yet
        exfalso
        have ho1 := (owners.ac_owner H.ho ⟨dst⟩ hdst _ (mem_of_get ha1)).2
        have ho2 := (owners.ac_owner H.ho ⟨lv⟩ hlv _ (mem_of_get hgd)).2
        rw [h] at hgd ho2
        have : lv = dst := ho2.trans ho1.symm
        rw [this, ha1] at hgd
        cases hgd
        rw [hnd] at hv
        cases hv.1
      · exact hagree lv { cid := id, bal := r2.abal } d2 hlv rfl h hgd
    | none =>
      obtain ⟨h0, hmem⟩ := committed.committed_fast_known H.hcd ⟨q⟩ hq2 ⟨lv⟩ hlv id r2 hr2 hc2
        hlvd (not_mem_of_get_none hgd)
      obtain ⟨f, hf⟩ := get_of_mem hmem
      have hv := committed.committed_fast H.hcd ⟨q⟩ hq2 ⟨lv⟩ hlv id r2 f hr2 hc2
        (not_mem_of_get_none hgd) h0 hf
      have hvd := committed.committed_fast_deps H.hcd ⟨q⟩ hq2 ⟨lv⟩ hlv id r2 f hr2 hc2
        (not_mem_of_get_none hgd) h0 hf
      have := safety.fast_proposed hS ⟨lv⟩ hlv ⟨dst⟩ hdst id _ f a1 hf hv.1 ha1 rfl
      exact (Same.symm ⟨this.1, this.2⟩).trans ⟨hv.2, hvd⟩
  exact ⟨(hsame.1.symm.trans hval), fun x => ((hsame.2 x).symm.trans (hvald x))⟩

/-- Lines 19–25: the fast path, or the slow path. -/
theorem decide_preaccept_key (g : GW) (H : Inv g) (_hS : safety g) (dst : MachineRef)
    (hdst : is_Replica dst g) (id : tId) (a : tPa) (r : tRec)
    (ha : (g.machines dst).fields.Replica_pa.get id = some a)
    (hr : (g.machines dst).fields.Replica_st.get id = some r)
    (hnd : a.done = false) (hb : r.bal = 0) (hph : r.phase = tPhase.PreAccepted) :
    (r.cmd = a.cmd ∧ r.initDep.Equiv a.deps) ∧
    (∀ (l1 : MachineRef) (k1 : tKey), is_Replica l1 g →
      k1 ∈ (g.machines l1).fields.Replica_ac → k1.bal ≥ 0) ∧
    (∀ (l1 : MachineRef) (f : tPa), is_Replica l1 g →
      (g.machines l1).fields.Replica_pa.get id = some f → f.fast = false) ∧
    (fsize ≤ (a.eqs.card : Int) →
      (∀ (l2 : MachineRef) (k2 : tKey) (a2 : tAc), is_Replica l2 g →
        (g.machines l2).fields.Replica_ac.get k2 = some a2 → k2.cid = id →
        a.cmd = a2.cmd ∧ a.deps.Equiv a2.deps) ∧
      (∀ (q : MachineRef) (r2 : tRec), is_Replica q g →
        (g.machines q).fields.Replica_st.get id = some r2 → r2.phase = tPhase.Committed →
        r2.cmd = a.cmd ∧ r2.dep.Equiv a.deps)) := by
  have hnofast : ∀ (l1 : MachineRef) (f : tPa), is_Replica l1 g →
      (g.machines l1).fields.Replica_pa.get id = some f → f.fast = false := by
    intro l1 f hl1 hf
    have ho1 := owners.pa_owner H.ho ⟨l1⟩ hl1 id (mem_of_get hf)
    have ho2 := owners.pa_owner H.ho ⟨dst⟩ hdst id (mem_of_get ha)
    have : l1 = dst := ho1.trans ho2.symm
    rw [this, ha] at hf
    cases hf
    cases hfa : a.fast with
    | false => rfl
    | true =>
      have := stages.fast_done H.hstg ⟨dst⟩ hdst id a ha hfa
      rw [hnd] at this; cases this
  refine ⟨?_, ?_, hnofast, ?_⟩
  · -- the replica's record has its command
    obtain ⟨h1, -⟩ := records.rec_pre H.hrec ⟨dst⟩ hdst id r hr hph
    have h3 := records.rec_seen H.hrec ⟨dst⟩ hdst id r hr (by rw [hph]; decide)
    have hv := inits.init_value H.hini ⟨dst⟩ hdst ⟨dst⟩ hdst id r a hr (by rw [← h1]; exact h3) ha
    have hvd := inits.init_deps H.hini ⟨dst⟩ hdst ⟨dst⟩ hdst id r a hr (by rw [← h1]; exact h3) ha
    exact ⟨h1.trans hv, hvd⟩
  · intro l1 k1 hl1 hk1
    exact (owners.ac_owner H.ho ⟨l1⟩ hl1 k1 hk1).1
  · intro hF
    -- the replica has not answered a `Recover` of its command
    have hL : ∀ (e : Msg E), is_eRecoverOK e → sent e g →
        (eRecoverOK_payload_of e).sender = dst → (eRecoverOK_payload_of e).cid = id →
        (eRecoverOK_payload_of e).phase ≠ tPhase.Initial ∧
          (eRecoverOK_payload_of e).phase ≠ tPhase.PreAccepted := by
      intro e he hs hsnd hcid
      exfalso
      have h1 := promises.promise_recorded H.hpm e he ⟨dst⟩ hdst r hs hsnd (by rw [hcid]; exact hr)
      have h2 := records.recok_abal H.hrec e he hs
      omega
    have hns : ¬ (a.done = true ∧ a.fast = false) := fun h => by
      rw [hnd] at h; cases h.1
    have hagree := fast_agrees g H dst hdst id a ha hF hL hns
    refine ⟨fun l2 k2 a2 hl2 ha2 hk2 => hagree l2 k2 a2 hl2 hk2 ha2, ?_⟩
    intro q r2 hq hr2 hc2
    obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader id r2.abal := ⟨_, rfl⟩
    have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp (hlvd ▸ committed.committed_leader H.hcd ⟨q⟩ hq id r2 hr2 hc2)
    cases hgd : (g.machines lv).fields.Replica_ac.get { cid := id, bal := r2.abal } with
    | some d2 =>
      have hv := committed.committed_slow H.hcd ⟨q⟩ hq ⟨lv⟩ hlv id r2 d2 hr2 hc2 hgd
      have hvd := committed.committed_slow_deps H.hcd ⟨q⟩ hq ⟨lv⟩ hlv id r2 d2 hr2 hc2 hgd
      have := hagree lv _ d2 hlv rfl hgd
      exact ⟨hv.2.symm.trans this.1.symm, fun x => ((hvd x).symm.trans (this.2 x).symm)⟩
    | none =>
      exfalso
      obtain ⟨h0, hmem⟩ := committed.committed_fast_known H.hcd ⟨q⟩ hq ⟨lv⟩ hlv id r2 hr2 hc2
        hlvd (not_mem_of_get_none hgd)
      obtain ⟨f, hf⟩ := get_of_mem hmem
      have hv := committed.committed_fast H.hcd ⟨q⟩ hq ⟨lv⟩ hlv id r2 f hr2 hc2
        (not_mem_of_get_none hgd) h0 hf
      have hvd := committed.committed_fast_deps H.hcd ⟨q⟩ hq ⟨lv⟩ hlv id r2 f hr2 hc2
        (not_mem_of_get_none hgd) h0 hf
      have := hnofast lv f hlv hf
      rw [hv.1] at this; cases this

/-- Lines 50–56 and 80: a recovery that heard from a quorum. -/
theorem decide_recover_key (g : GW) (H : Inv g) (hS : safety g) (dst : MachineRef)
    (hdst : is_Replica dst g) (id : tId) (r : tRec) (a : tRc)
    (_hr : (g.machines dst).fields.Replica_st.get id = some r)
    (ha : (g.machines dst).fields.Replica_rc.get { cid := id, bal := r.bal } = some a)
    (hq : qsize ≤ (a.acks.card : Int)) :
    (∀ (l1 : MachineRef) (k1 : tKey) (a1 : tAc), is_Replica l1 g →
      (g.machines l1).fields.Replica_ac.get k1 = some a1 → a1.done = true → k1.cid = id →
      k1.bal < r.bal → SafeAt a a1.cmd a1.deps) ∧
    (∀ (l1 : MachineRef) (f : tPa), is_Replica l1 g →
      (g.machines l1).fields.Replica_pa.get id = some f → f.fast = true →
      SafeAt a f.cmd f.deps) ∧
    (a.com = true →
      (∀ (l2 : MachineRef) (k2 : tKey) (a2 : tAc), is_Replica l2 g →
        (g.machines l2).fields.Replica_ac.get k2 = some a2 → k2.cid = id → r.bal < k2.bal →
        a.vcmd = a2.cmd ∧ a.vdeps.Equiv a2.deps) ∧
      (∀ (q : MachineRef) (r2 : tRec), is_Replica q g →
        (g.machines q).fields.Replica_st.get id = some r2 → r2.phase = tPhase.Committed →
        r2.cmd = a.vcmd ∧ r2.dep.Equiv a.vdeps)) := by
  refine ⟨?_, ?_, ?_⟩
  · intro l1 k1 a1 hl1 ha1 hd1 hk1 hlt
    exact recover_decided g H hS l1 hl1 k1 a1 ha1 hd1 dst hdst _ a ha hq hk1 hlt
  · intro l1 f hl1 hf hfast
    exact recover_fast g H hS l1 hl1 id f hf hfast dst hdst _ a ha hq rfl
  · intro hcom
    have hvm := recovery.rc_vfrom H.hrcv ⟨dst⟩ hdst _ a ha (Or.inl hcom)
    obtain ⟨e3, he3, hs3, hsnd3, hin3, hb3⟩ :=
      witnesses.rc_replied H.hw ⟨dst⟩ hdst _ a a.vfrom ha hvm
    obtain ⟨-, hc3, hcom3, -⟩ :=
      recovery.rc_v H.hrcv ⟨dst⟩ hdst _ a e3 he3 ha (Or.inl hcom) hs3 hsnd3 hin3 hb3
    have hd3 := recovery.rc_v_deps H.hrcv ⟨dst⟩ hdst _ a e3 he3 ha (Or.inl hcom) hs3 hsnd3 hin3 hb3
    have hsh := records.recok_abal H.hrec e3 he3 hs3
    obtain ⟨hA, hB⟩ := reply_committed_agree g H hS e3 he3 hs3 (hcom3 hcom)
    have hin3' : (eRecoverOK_payload_of e3).cid = id := hin3
    have hb3' : (eRecoverOK_payload_of e3).ballot = r.bal := hb3
    refine ⟨fun l2 k2 a2 hl2 ha2 hk2 hlt => ?_, fun q r2 hq2 hr2 hc2 => ?_⟩
    · obtain ⟨h1, h2⟩ := hA l2 k2 a2 hl2 ha2 (hk2.trans hin3'.symm) (by omega)
      exact ⟨hc3.symm.trans h1, fun x => ((hd3 x).symm.trans (h2 x))⟩
    · obtain ⟨h1, h2⟩ := hB q r2 hq2 (by rw [hin3']; exact hr2) hc2
      exact ⟨h1.trans hc3, fun x => ((h2 x).trans (hd3 x))⟩

/-- Lines 61–79: a recovery past line 57. -/
theorem validating_key (g : GW) (H : Inv g) (hS : safety g) (dst : MachineRef)
    (hdst : is_Replica dst g) (id : tId) (r : tRec) (a : tRc)
    (_hr : (g.machines dst).fields.Replica_st.get id = some r)
    (ha : (g.machines dst).fields.Replica_rc.get { cid := id, bal := r.bal } = some a)
    (hst : a.stage = 1 ∨ a.stage = 2) :
    (∀ (l1 : MachineRef) (k1 : tKey) (a1 : tAc), is_Replica l1 g →
      (g.machines l1).fields.Replica_ac.get k1 = some a1 → a1.done = true → k1.cid = id →
      k1.bal < r.bal → ValidFacts g dst id a a1.cmd a1.deps) ∧
    (∀ (l1 : MachineRef) (f : tPa), is_Replica l1 g →
      (g.machines l1).fields.Replica_pa.get id = some f → f.fast = true →
      ValidFacts g dst id a f.cmd f.deps) ∧
    (a.late = true → a.lphase = tPhase.Committed →
      (∀ (l2 : MachineRef) (k2 : tKey) (a2 : tAc), is_Replica l2 g →
        (g.machines l2).fields.Replica_ac.get k2 = some a2 → k2.cid = id → r.bal < k2.bal →
        a.lcmd = a2.cmd ∧ a.ldeps.Equiv a2.deps) ∧
      (∀ (q : MachineRef) (r2 : tRec), is_Replica q g →
        (g.machines q).fields.Replica_st.get id = some r2 → r2.phase = tPhase.Committed →
        r2.cmd = a.lcmd ∧ r2.dep.Equiv a.ldeps)) := by
  obtain ⟨hcom, hacc, -, -, -⟩ := evidence.rc_validating H.hev ⟨dst⟩ hdst _ a ha hst
  have hq := evidence.rc_quorum H.hev ⟨dst⟩ hdst _ a ha (by omega)
  refine ⟨?_, ?_, ?_⟩
  · intro l1 k1 a1 hl1 ha1 hd1 hk1 hlt
    exact valid_decided g H hS l1 hl1 k1 a1 ha1 hd1 dst hdst { cid := id, bal := r.bal } a ha hq
      hk1 hlt hcom hacc
  · intro l1 f hl1 hf hfast
    exact valid_fast g H hS l1 hl1 id f hf hfast dst hdst _ a ha rfl hq hcom hacc
  · intro hl hpc
    obtain ⟨e, he, hs, hsnd, hcid, hbal⟩ := witnesses.rc_lfrom H.hw ⟨dst⟩ hdst _ a ha hl
    obtain ⟨hp, hc3⟩ := recovery.rc_l H.hrcv ⟨dst⟩ hdst _ a e he ha hl hs hsnd hcid hbal
    have hd3 := recovery.rc_l_deps H.hrcv ⟨dst⟩ hdst _ a e he ha hl hs hsnd hcid hbal
    have hsh := records.recok_abal H.hrec e he hs
    obtain ⟨hA, hB⟩ := reply_committed_agree g H hS e he hs (hp.trans hpc)
    have hcid' : (eRecoverOK_payload_of e).cid = id := hcid
    have hbal' : (eRecoverOK_payload_of e).ballot = r.bal := hbal
    refine ⟨fun l2 k2 a2 hl2 ha2 hk2 hlt => ?_, fun q r2 hq2 hr2 hc2 => ?_⟩
    · obtain ⟨h1, h2⟩ := hA l2 k2 a2 hl2 ha2 (hk2.trans hcid'.symm) (by omega)
      exact ⟨hc3.symm.trans h1, fun x => ((hd3 x).symm.trans (h2 x))⟩
    · obtain ⟨h1, h2⟩ := hB q r2 hq2 (by rw [hcid']; exact hr2) hc2
      exact ⟨h1.trans hc3, fun x => ((h2 x).trans (hd3 x))⟩

/-- Lines 37–42: a `Commit` has the value of every committed record. -/
theorem commit_key (g : GW) (H : Inv g) (hS : safety g) (e : Msg E) (he : is_eCommit e)
    (hs : sent e g) :
    ∀ (q : MachineRef) (r2 : tRec), is_Replica q g →
      (g.machines q).fields.Replica_st.get (eCommit_payload_of e).cid = some r2 →
      r2.phase = tPhase.Committed →
      r2.cmd = (eCommit_payload_of e).cmd ∧ r2.dep.Equiv (eCommit_payload_of e).deps := by
  intro q r2 hq hr2 hc2
  obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader (eCommit_payload_of e).cid
      (eCommit_payload_of e).ballot := ⟨_, rfl⟩
  have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp (hlvd ▸ decisions.commit_leader H.hdec e he hs)
  cases hgd : (g.machines lv).fields.Replica_ac.get
      { cid := (eCommit_payload_of e).cid, bal := (eCommit_payload_of e).ballot } with
  | some d0 =>
    have hv := decisions.commit_slow H.hdec e he ⟨lv⟩ hlv d0 hs hgd
    have hvd := decisions.commit_slow_deps H.hdec e he ⟨lv⟩ hlv d0 hs hgd
    have := committed_agrees_decided g H hS lv hlv _ d0 hgd hv.1 q hq r2 hr2 hc2
    exact ⟨this.1.symm.trans hv.2, fun x => ((this.2 x).symm.trans (hvd x))⟩
  | none =>
    obtain ⟨h0, hmem⟩ := decisions.commit_fast_known H.hdec e he ⟨lv⟩ hlv hs hlvd
      (not_mem_of_get_none hgd)
    obtain ⟨f, hf⟩ := get_of_mem hmem
    have hv := decisions.commit_fast H.hdec e he ⟨lv⟩ hlv f hs (not_mem_of_get_none hgd) h0 hf
    have hvd := decisions.commit_fast_deps H.hdec e he ⟨lv⟩ hlv f hs (not_mem_of_get_none hgd) h0 hf
    -- the record's own origin
    obtain ⟨lw, hlwd⟩ : ∃ lw, lw = leader (eCommit_payload_of e).cid r2.abal := ⟨_, rfl⟩
    have hlw : is_Replica lw g := (config.replicas_kind H.hc _).mp (hlwd ▸ committed.committed_leader H.hcd ⟨q⟩ hq _ r2 hr2 hc2)
    cases hgd2 : (g.machines lw).fields.Replica_ac.get
        { cid := (eCommit_payload_of e).cid, bal := r2.abal } with
    | some d2 =>
      have hv2 := committed.committed_slow H.hcd ⟨q⟩ hq ⟨lw⟩ hlw _ r2 d2 hr2 hc2 hgd2
      have hv2d := committed.committed_slow_deps H.hcd ⟨q⟩ hq ⟨lw⟩ hlw _ r2 d2 hr2 hc2 hgd2
      have := safety.fast_proposed hS ⟨lv⟩ hlv ⟨lw⟩ hlw _ _ f d2 hf hv.1 hgd2 rfl
      exact ⟨hv2.2.symm.trans (this.1.symm.trans hv.2),
        fun x => ((hv2d x).symm.trans ((this.2 x).symm.trans (hvd x)))⟩
    | none =>
      obtain ⟨h02, hmem2⟩ := committed.committed_fast_known H.hcd ⟨q⟩ hq ⟨lw⟩ hlw _ r2 hr2 hc2
        hlwd (not_mem_of_get_none hgd2)
      obtain ⟨f2, hf2⟩ := get_of_mem hmem2
      have hv2 := committed.committed_fast H.hcd ⟨q⟩ hq ⟨lw⟩ hlw _ r2 f2 hr2 hc2
        (not_mem_of_get_none hgd2) h02 hf2
      have hv2d := committed.committed_fast_deps H.hcd ⟨q⟩ hq ⟨lw⟩ hlw _ r2 f2 hr2 hc2
        (not_mem_of_get_none hgd2) h02 hf2
      have ho1 := owners.pa_owner H.ho ⟨lv⟩ hlv _ hmem
      have ho2 := owners.pa_owner H.ho ⟨lw⟩ hlw _ hmem2
      have : lw = lv := ho2.trans ho1.symm
      subst this
      rw [hf] at hf2
      cases hf2
      exact ⟨hv2.2.symm.trans hv.2, fun x => ((hv2d x).symm.trans (hvd x))⟩

/-! ### The obligations -/

/-- The lemmas, from the premises of `safety`'s obligations. -/
theorem Inv.of_prem {g : GW}
    (h : safety g ∧ config g ∧ senders g ∧ sizes g ∧ leaders g ∧ conflict_facts g ∧ owners g ∧
      stages g ∧ records g ∧ inits g ∧ prereplies g ∧ candidates g ∧ values g ∧ voters g ∧
      ordering g ∧ phase1 g ∧ votes g ∧ promises g ∧ recovery g ∧ decisions g ∧ committed g ∧
      reported g ∧ evidence g ∧ outcomes g ∧ validated g ∧ belated g ∧ invalidated g ∧ waiting g ∧
      entries g ∧ com_entries g ∧ fastpath g ∧ witnesses g ∧ accepted g) : Inv g := by
  obtain ⟨-, hc, hsd, hsz, hld, hcf, ho, hstg, hrec, hini, hprr, hcnd, hval, hvo, hord, hph, hvt,
    hpm, hrcv, hdec, hcd, hrp, hev, hout, hvd, hbl, hivd, hwt, hen, hce, hfp, hw, hacc⟩ := h
  exact ⟨hc, hsd, hsz, hld, hcf, ho, hstg, hrec, hini, hprr, hcnd, hval, hvo, hord, hph, hvt, hpm,
    hrcv, hdec, hcd, hrp, hev, hout, hvd, hbl, hivd, hwt, hen, hce, hfp, hw, hacc⟩

set_option hygiene false in
/-- The two halves of each of `safety`'s invariants, as hypotheses of their own, in place of
`hT : safety g`. Each of the three concludes a payload equation and a set equation, and the
solvers instantiate such a hypothesis only for a goal that names a member of the sets. -/
scoped macro "safety_halves" : tactic => `(tactic| (
  have dp := fun (l1 : Replica) h1 (l2 : Replica) h2 (k1 k2 : tKey) (a1 a2 : tAc)
      p1 p2 p3 p4 p5 =>
    (safety.decided_proposed hT l1 h1 l2 h2 k1 k2 a1 a2 p1 p2 p3 p4 p5).1
  have dpd := fun (l1 : Replica) h1 (l2 : Replica) h2 (k1 k2 : tKey) (a1 a2 : tAc)
      p1 p2 p3 p4 p5 =>
    (safety.decided_proposed hT l1 h1 l2 h2 k1 k2 a1 a2 p1 p2 p3 p4 p5).2
  have fp := fun (l1 : Replica) h1 (l2 : Replica) h2 (i : tId) (k2 : tKey) (f : tPa) (a2 : tAc)
      p1 p2 p3 p4 =>
    (safety.fast_proposed hT l1 h1 l2 h2 i k2 f a2 p1 p2 p3 p4).1
  have fpd := fun (l1 : Replica) h1 (l2 : Replica) h2 (i : tId) (k2 : tKey) (f : tPa) (a2 : tAc)
      p1 p2 p3 p4 =>
    (safety.fast_proposed hT l1 h1 l2 h2 i k2 f a2 p1 p2 p3 p4).2
  have ag := fun (p : Replica) hp (q : Replica) hq (i : tId) (r1 r2 : tRec) p1 p2 p3 p4 =>
    (safety.agreement hT p hp q hq i r1 r2 p1 p2 p3 p4).1
  have agd := fun (p : Replica) hp (q : Replica) hq (i : tId) (r1 r2 : tRec) p1 p2 p3 p4 =>
    (safety.agreement hT p hp q hq i r1 r2 p1 p2 p3 p4).2
  clear hT))

end EPaxos
