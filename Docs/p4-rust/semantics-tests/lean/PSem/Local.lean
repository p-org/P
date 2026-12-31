/- Facts about one machine's record: which steps look at the buffer, the specs and other machines. -/
import PSem.Lists
open Classical Reduction
namespace P
variable {P : Prog}

theorem push_eq {m r} (h : r.st ≠ .halted) : push m r = { r with b := r.b ++ [m] } := by
  unfold push; split
  · contradiction
  · rfl
theorem push_halted {m r} (h : r.st = .halted) : push m r = r := by
  unfold push; rw [h]
@[simp] theorem push_st {m r} : (push m r).st = r.st := by unfold push; split <;> rfl
@[simp] theorem push_σ {m r} : (push m r).σ = r.σ := by unfold push; split <;> rfl
@[simp] theorem push_kind {m r} : (push m r).kind = r.kind := by unfold push; split <;> rfl
@[simp] theorem push_q {m r} : (push m r).q = r.q := by unfold push; split <;> rfl
@[simp] theorem push_n {m r} : (push m r).n = r.n := by unfold push; split <;> rfl
@[simp] theorem push_i {m r} : (push m r).i = r.i := by unfold push; split <;> rfl
@[simp] theorem push_rcv {m r} : (push m r).rcv = r.rcv := by unfold push; split <;> rfl
@[simp] theorem pushO_st {d z r} : (pushO d z r).st = r.st := by unfold pushO; split <;> (try split) <;> simp
@[simp] theorem pushO_σ {d z r} : (pushO d z r).σ = r.σ := by unfold pushO; split <;> (try split) <;> simp
@[simp] theorem pushO_kind {d z r} : (pushO d z r).kind = r.kind := by unfold pushO; split <;> (try split) <;> simp
@[simp] theorem pushO_q {d z r} : (pushO d z r).q = r.q := by unfold pushO; split <;> (try split) <;> simp
@[simp] theorem pushO_n {d z r} : (pushO d z r).n = r.n := by unfold pushO; split <;> (try split) <;> simp
@[simp] theorem pushO_i {d z r} : (pushO d z r).i = r.i := by unfold pushO; split <;> (try split) <;> simp
@[simp] theorem pushO_rcv {d z r} : (pushO d z r).rcv = r.rcv := by unfold pushO; split <;> (try split) <;> simp
@[simp] theorem pushO_none {z r} : pushO none z r = r := rfl
/-- a delivery changes at most the buffer -/
theorem pushO_b (d z r) : pushO d z r = { r with b := (pushO d z r).b } := by
  unfold pushO; split <;> (try split) <;> (try (unfold push; split)) <;> rfl

/-- `r2` follows from `r` without looking at the buffer -/
def BFree (T : Rec → Rec → Prop) (r r2 : Rec) : Prop :=
  r.st ≠ .halted ∧ ((r2.st = .halted ∧ r2.b = [] ∧ ∀ b', T { r with b := b' } r2) ∨
    (r2.st ≠ .halted ∧ r2.b = r.b ∧ ∀ b', T { r with b := b' } { r2 with b := b' }))

theorem loc_b {a r r2} (h : Loc P a r r2) : BFree (Loc P a) r r2 := by
  cases h
  case haltNow h => exact ⟨by simp [h], .inl ⟨rfl, rfl, fun b' => .haltNow h⟩⟩
  all_goals refine ⟨by simp [*], .inr ⟨?_, rfl, fun b' => ?_⟩⟩
  case enterNow.refine_1 => dsimp only; split <;> simp
  case assign.refine_2 h1 h2 => exact Loc.assign (r := { r with b := b' }) h1 h2
  case choose.refine_2 h1 h2 h3 => exact Loc.choose (r := { r with b := b' }) h1 h2 h3
  case assert.refine_2 h1 h2 => exact Loc.assert (r := { r with b := b' }) h1 h2
  case assume.refine_2 h1 h2 => exact Loc.assume (r := { r with b := b' }) h1 h2
  case ite.refine_2 h1 h2 => exact Loc.ite (r := { r with b := b' }) h1 h2
  case whileT.refine_2 h1 h2 => exact Loc.whileT (r := { r with b := b' }) h1 h2
  case whileF.refine_2 h1 h2 => exact Loc.whileF (r := { r with b := b' }) h1 h2
  case receive.refine_2 h1 => exact Loc.receive (r := { r with b := b' }) h1
  case goto.refine_2 h1 => exact Loc.goto (r := { r with b := b' }) h1
  case enterNow.refine_2 h1 h2 h3 => exact Loc.enterNow (r := { r with b := b' }) h1 h2 h3
  case enterIn.refine_2 h1 h2 h3 h4 => exact Loc.enterIn (r := { r with b := b' }) h1 h2 h3 h4
  case raiseOn.refine_2 h1 h2 h3 => exact Loc.raiseOn (r := { r with b := b' }) h1 h2 h3
  case raiseIgnore.refine_2 h1 h2 h3 h4 => exact Loc.raiseIgnore (r := { r with b := b' }) h1 h2 h3 h4
  case raiseHalt.refine_2 h1 h2 h3 h4 h5 h6 => exact Loc.raiseHalt (r := { r with b := b' }) h1 h2 h3 h4 h5 h6
  case halt.refine_2 h1 => exact Loc.halt (r := { r with b := b' }) h1
  case fin.refine_2 h1 => exact Loc.fin (r := { r with b := b' }) h1
  case endSeg.refine_2 h1 => exact Loc.endSeg (r := { r with b := b' }) h1
  all_goals simp

theorem loc_same {a r r2} (h : Loc P a r r2) :
    r2.kind = r.kind ∧ r2.n = r.n ∧ r2.rcv = r.rcv := by
  cases h <;> exact ⟨rfl, rfl, rfl⟩

theorem act_b {kd S a r e r2} (h : Act P kd S a r e r2) : BFree (Act P kd S a · e ·) r r2 := by
  cases h
  case loc h =>
    obtain ⟨h1, h2⟩ := loc_b h
    refine ⟨h1, ?_⟩
    rcases h2 with ⟨h2, h3, h4⟩ | ⟨h2, h3, h4⟩
    · exact .inl ⟨h2, h3, fun b' => .loc (h4 b')⟩
    · exact .inr ⟨h2, h3, fun b' => .loc (h4 b')⟩
  case crash h1 h2 =>
    exact ⟨h2, .inr ⟨by simp, rfl, fun b' => Act.crash (r := { r with b := b' }) h1 h2⟩⟩
  all_goals refine ⟨by simp [*], .inr ⟨by simp, rfl, fun b' => ?_⟩⟩
  case assertS h1 h2 => exact .assertS h1 h2
  case assumeS h1 h2 => exact .assumeS h1 h2
  case send h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    exact Act.send (r := { r with b := b' }) h1 h2 h3 h4 h5 h6 h7 h8 h9 h10
  case sendSplit h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    exact Act.sendSplit (r := { r with b := b' }) h1 h2 h3 h4 h5 h6 h7 h8 h9 h10
  case put h1 => exact .put h1
  case announce h1 h2 h3 h4 h5 => exact Act.announce (r := { r with b := b' }) h1 h2 h3 h4 h5
  case new h1 h2 h3 => exact Act.new (r := { r with b := b' }) h1 h2 h3

theorem act_kind {kd S a r e r2} (h : Act P kd S a r e r2) : r2.kind = r.kind := by
  cases h
  case loc h => exact (loc_same h).1
  all_goals rfl

theorem go_b {a r k r2} (h : Go P a r k r2) : r.st ≠ .halted ∧ r2.st ≠ .halted ∧ r2.b = r.b ∧
    ∀ b', Go P a { r with b := b' } k { r2 with b := b' } := by
  cases h
  case takeIgnore h1 h2 h3 => exact ⟨by simp [h1], by simp [h1], rfl, fun b' => .takeIgnore h1 h2 h3⟩
  all_goals refine ⟨by simp [*], by simp, rfl, fun b' => ?_⟩
  case entry h1 h2 => exact Go.entry (r := { r with b := b' }) h1 h2
  case takeOn h1 h2 => exact Go.takeOn (r := { r with b := b' }) h1 h2
  case takeHalt h1 h2 h3 h4 => exact Go.takeHalt (r := { r with b := b' }) h1 h2 h3 h4
  case resume h1 h2 => exact Go.resume (r := { r with b := b' }) h1 h2
  case resumeHalt h1 h2 h3 => exact Go.resumeHalt (r := { r with b := b' }) h1 h2 h3
  case idleReady h1 h2 => exact Go.idleReady (r := { r with b := b' }) h1 h2
  case idleWait h1 => exact Go.idleWait (r := { r with b := b' }) h1
  case act h1 h2 h3 => exact Go.act (r := { r with b := b' }) h1 h2 h3
  case restartEntry h1 h2 h3 => exact Go.restartEntry (r := { r with b := b' }) h1 h2 h3
  case restart h1 h2 h3 => exact Go.restart (r := { r with b := b' }) h1 h2 h3

theorem go_same {a r k r2} (h : Go P a r k r2) : r2.kind = r.kind ∧ r2.n = r.n ∧ r2.rcv = r.rcv := by
  cases h <;> exact ⟨rfl, rfl, rfl⟩

theorem mstep_kind {kd S a r e r2} (h : MStep P kd S a r e r2) : r2.kind = r.kind := by
  cases h
  case take h _ => exact (go_same h).1
  case idle _ h => exact (go_same h).1
  case free h => exact (go_same h).1
  case act h => exact act_kind h

/-- more machines do not disable a step -/
theorem act_kd {kd kd' S a r e r2} (h : Act P kd S a r e r2) (hk : ∀ z k, kd z = some k → kd' z = some k) :
    Act P kd' S a r e r2 := by
  cases h
  case loc h => exact .loc h
  case crash h1 h2 => exact .crash h1 h2
  case assertS h1 h2 => exact .assertS h1 h2
  case assumeS h1 h2 => exact .assumeS h1 h2
  case send h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 => exact .send h1 h2 h3 (hk _ _ h4) h5 h6 h7 h8 h9 h10
  case sendSplit h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 => exact .sendSplit h1 h2 h3 (hk _ _ h4) h5 h6 h7 h8 h9 h10
  case put h1 => exact .put h1
  case announce h1 h2 h3 h4 h5 => exact .announce h1 h2 h3 h4 h5
  case new h1 h2 h3 => exact .new h1 h2 h3

theorem mstep_kd {kd kd' S a r e r2} (h : MStep P kd S a r e r2)
    (hk : ∀ z k, kd z = some k → kd' z = some k) : MStep P kd' S a r e r2 := by
  cases h
  case take h h' => exact .take h h'
  case idle h' h => exact .idle h h'
  case free h => exact .free h
  case act h => exact .act (act_kd h hk)

theorem coderr_kd {kd kd' S a r} (h : CodeErr P kd S a r) (hk : ∀ z k, kd z = some k → kd' z = some k) :
    CodeErr P kd' S a r := by
  cases h
  case send h1 h2 h3 h4 h5 => exact .send h1 h2 h3 (hk _ _ h4) h5
  case assign h1 h2 => exact .assign h1 h2
  case choose h1 h2 => exact .choose h1 h2
  case assert h1 h2 => exact .assert h1 h2
  case assume h1 h2 => exact .assume h1 h2
  case assertS h1 h2 => exact .assertS h1 h2
  case assumeS h1 h2 => exact .assumeS h1 h2
  case ite h1 h2 => exact .ite h1 h2
  case «while» h1 h2 => exact .while h1 h2
  case enterNow h1 h2 => exact .enterNow h1 h2
  case raiseArg h1 h2 => exact .raiseArg h1 h2
  case raise h1 h2 h3 h4 => exact .raise h1 h2 h3 h4
  case sendArg h1 h2 => exact .sendArg h1 h2
  case announce h1 h2 => exact .announce h1 h2
  case new h1 h2 => exact .new h1 h2

theorem coderr_b {kd S a r} (h : CodeErr P kd S a r) (b' : List Msg) :
    CodeErr P kd S a { r with b := b' } := by
  cases h
  case send h1 h2 h3 h4 h5 => exact .send h1 h2 h3 h4 h5
  case assign h1 h2 => exact .assign h1 h2
  case choose h1 h2 => exact .choose h1 h2
  case assert h1 h2 => exact .assert h1 h2
  case assume h1 h2 => exact .assume h1 h2
  case assertS h1 h2 => exact .assertS h1 h2
  case assumeS h1 h2 => exact .assumeS h1 h2
  case ite h1 h2 => exact .ite h1 h2
  case «while» h1 h2 => exact .while h1 h2
  case enterNow h1 h2 => exact .enterNow h1 h2
  case raiseArg h1 h2 => exact .raiseArg h1 h2
  case raise h1 h2 h3 h4 => exact .raise h1 h2 h3 h4
  case sendArg h1 h2 => exact .sendArg h1 h2
  case announce h1 h2 => exact .announce h1 h2
  case new h1 h2 => exact .new h1 h2

/-- `Acc` does not depend on the buffer -/
theorem acc_b (r : Rec) (b') : Acc P { r with b := b' } = Acc P r := rfl

/-- `Mono`: a step stays possible when a message is appended, unless it is `Idle` -/
theorem mstep_push {kd S a r e r2} (h : MStep P kd S a r e r2) (m : Msg)
    (hi : (∀ κ, r2.st ≠ .run κ .idle) ∨ ∀ r', ¬ Go P a r .idle r') :
    MStep P kd S a (push m r) e (push m r2) := by
  cases h
  case take m' r' b' h h' =>
    obtain ⟨h1, h2, h3, h4⟩ := go_b h
    rw [push_eq h1, push_eq (r := { r' with b := b', rcv := r.rcv ++ [m'] }) h2]
    exact MStep.take (r := { r with b := r.b ++ [m] }) (r' := { r' with b := r.b ++ [m] }) (h4 _) (h'.append [m])
  case idle _ h =>
    rcases hi with hi | hi
    · cases h
      · exact absurd rfl (hi _)
      · exact absurd rfl (hi _)
    · exact absurd h (hi _)
  case free h =>
    obtain ⟨h1, h2, h3, h4⟩ := go_b h
    rw [push_eq h1, push_eq h2, h3]
    exact .free (h4 _)
  case act h =>
    obtain ⟨h1, h2⟩ := act_b h
    rw [push_eq h1]
    rcases h2 with ⟨h2, _, h4⟩ | ⟨h2, h3, h4⟩
    · rw [push_halted h2]; exact .act (h4 _)
    · rw [push_eq h2, h3]; exact .act (h4 _)

theorem mstep_pushO {kd S a r e r2} (h : MStep P kd S a r e r2) (d z)
    (hi : (∃ m, d = some (m, z)) → (∀ κ, r2.st ≠ .run κ .idle) ∨ ∀ r', ¬ Go P a r .idle r') :
    MStep P kd S a (pushO d z r) e (pushO d z r2) := by
  unfold pushO
  split
  · next m t =>
    split
    · next hz => subst hz; exact mstep_push h m (hi ⟨m, rfl⟩)
    · exact h
  · exact h

theorem merr_push {kd S a r} (h : MErr P kd S a r) (m : Msg) : MErr P kd S a (push m r) := by
  cases h
  case take m' b' h1 h2 h3 h4 h5 =>
    rw [push_eq (by simp [h1])]
    exact MErr.take (r := { r with b := r.b ++ [m] }) h1 (h2.append [m]) h3 h4 h5
  case code h =>
    by_cases hs : r.st = .halted
    · rw [push_halted hs]; exact .code h
    · rw [push_eq hs]; exact .code (coderr_b h _)

theorem merr_pushO {kd S a r} (h : MErr P kd S a r) (d z) : MErr P kd S a (pushO d z r) := by
  unfold pushO; split
  · split
    · exact merr_push h _
    · exact h
  · exact h

/-! ### steps of a machine whose part is past its non-moving step -/

/-- the machine is inside a part, in mode `d` -/
def Mid (P : Prog) (kd : Addr → Option Kind) (a : Addr) (r : Rec) (d : Mode) : Prop :=
  ∃ κ, r.st = .run κ d ∧ ∀ s κ', κ = s :: κ' → ¬ StopAt P kd a r s d

theorem phaseR_iff {kd a r p} (hp : p ≠ .stop) :
    phaseR P kd a r = p ↔ ∃ d, Mid P kd a r d ∧ d.phase = p := by
  unfold phaseR Mid
  constructor
  · intro h
    split at h
    · next s κ d hs =>
      split at h
      · exact absurd h.symm hp
      · next hn =>
        exact ⟨d, ⟨_, hs, by intro s' κ' e; cases e; exact hn⟩, h⟩
    · next d hs => exact ⟨d, ⟨_, hs, by intro s' κ' e; cases e⟩, h⟩
    · exact absurd h.symm hp
  · rintro ⟨d, ⟨κ, hs, hn⟩, hd⟩
    cases κ with
    | nil => simp only [hs]; exact hd
    | cons s κ => simp only [hs]; rw [ite_eq_right (hn s κ rfl)]; exact hd

/-- all references that the code of `r` can use in the next step exist in `kd` -/
def RefsIn (kd : Addr → Option Kind) (r : Rec) : Prop := ∀ x, r.σ.has x → (kd x).isSome

theorem kd_ext {kd kd1 : Addr → Option Kind} (hk : ∀ z k, kd z = some k → kd1 z = some k)
    {z k} (h : kd1 z = some k) (hz : (kd z).isSome) : kd z = some k := by
  obtain ⟨k', hk'⟩ := Option.isSome_iff_exists.1 hz
  rw [hk z k' hk'] at h; rw [hk', ← h]

theorem expr_target {kd : Addr → Option Kind} {a r} (hr : RefsIn kd r) (ha : (kd a).isSome) {et : Expr} {t p}
    (h : et.ev a r.σ = some (.ref t p)) : (kd t).isSome := by
  rcases et.loc a r.σ _ h t rfl with h | h
  · rw [h]; exact ha
  · exact hr t h

theorem not_fail {S k ev v} (h : ¬ Observed P k ev) : ¬ SpecFail P S k ev v :=
  fun ⟨s, h1, h2, _⟩ => h ⟨s, h1, h2⟩
theorem specRun_id {k ev v} (h : ¬ Observed P k ev) : specRun P k ev v = id := by
  funext S s
  unfold specRun
  rw [ite_eq_right (fun h' => h ⟨s, h'⟩)]; rfl

/-- What a late step does: it could also happen earlier, when fewer machines existed and the specs
were in another state; it does not run specs; and what it adds to `H` and to buffers is invisible. -/
structure LateEff (P : Prog) (kd : Addr → Option Kind) (e : Eff) : Prop where
  sp : e.sp = id
  hist : ∀ h ∈ e.hist, ¬ h.vis P
  del : ∀ m t, e.del = some (m, t) → ∃ k, kd t = some k ∧ ¬ split P k

theorem late_step {kd kd1 : Addr → Option Kind} {S S1 a r e r2 d} (h : MStep P kd1 S1 a r e r2)
    (hm : Mid P kd1 a r d) (hd : d ≠ .fresh)
    (hk : ∀ z k, kd z = some k → kd1 z = some k) (hr : RefsIn kd r) (ha : (kd a).isSome) :
    Act P kd S a r e r2 ∧ LateEff P kd e := by
  obtain ⟨κ, hst, hn⟩ := hm
  cases h
  case take h _ => cases h <;> simp_all
  case idle _ h => cases h <;> simp_all
  case free h => cases h <;> simp_all
  case act h =>
  cases h
  case loc h => exact ⟨.loc h, rfl, by simp, by simp⟩
  case crash h1 h2 => exact ⟨.crash h1 h2, rfl, by simp, by simp [hst, Status.pending]⟩
  case put h1 => simp_all
  case assertS h1 h2 =>
    rw [h1] at hst; cases hst
    exact absurd (.inl ⟨trivial, hd⟩) (hn _ _ rfl)
  case assumeS h1 h2 =>
    rw [h1] at hst; cases hst
    exact absurd (.inl ⟨trivial, hd⟩) (hn _ _ rfl)
  case send t p v k h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    rw [h1] at hst; cases hst
    have hv := fun h => hn _ _ rfl (.inl ⟨h, hd⟩)
    simp only [Visible, imp_false, not_or] at hv
    have h4' := kd_ext hk h4 (expr_target hr ha h2)
    refine ⟨.send h1 h2 h3 h4' h5 h6 h7 h8 (not_fail hv.1) h10, specRun_id hv.1, ?_, ?_⟩
    · intro x hx
      rw [List.mem_singleton] at hx; subst hx
      rintro (h | h | ⟨t', k', h, h'⟩)
      · exact hv.1 h
      · exact hv.2.1 h
      · cases h; exact h10 h'
    · intro m t' h; cases h; exact ⟨k, h4', h10⟩
  case sendSplit t p v k h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    rw [h1] at hst; cases hst
    exact absurd (.inl ⟨.inr (.inr ⟨t, p, k, h2, h4, h10⟩), hd⟩) (hn _ _ rfl)
  case announce h1 h2 h3 h4 h5 =>
    rw [h1] at hst; cases hst
    have hv := fun h => hn _ _ rfl (.inl ⟨h, hd⟩)
    simp only [Visible, imp_false, not_or] at hv
    refine ⟨.announce h1 h2 h3 h4 (not_fail hv.1), specRun_id hv.1, ?_, by simp⟩
    intro x hx
    rw [List.mem_singleton] at hx; subst hx
    rintro (h | h | ⟨t', k', h, h'⟩)
    · exact hv.1 h
    · exact hv.2 h
    · cases h
  case new h1 h2 h3 =>
    rw [h1] at hst; cases hst
    have hv := fun h => hn _ _ rfl (.inl ⟨h, hd⟩)
    refine ⟨.new h1 h2 h3, rfl, ?_, by simp⟩
    intro x hx
    rw [List.mem_singleton] at hx; subst hx
    exact hv

theorem late_err {kd kd1 : Addr → Option Kind} {S S1 a r d} (h : MErr P kd1 S1 a r)
    (hm : Mid P kd1 a r d) (hd : d ≠ .fresh)
    (hk : ∀ z k, kd z = some k → kd1 z = some k) (hr : RefsIn kd r) (ha : (kd a).isSome) :
    CodeErr P kd S a r := by
  obtain ⟨κ, hst, hn⟩ := hm
  cases h
  case take h _ _ _ _ => simp_all
  case code h =>
  cases h
  case assertS h1 h2 =>
    rw [h1] at hst; cases hst
    exact absurd (.inl ⟨trivial, hd⟩) (hn _ _ rfl)
  case assumeS h1 h2 =>
    rw [h1] at hst; cases hst
    exact absurd (.inl ⟨trivial, hd⟩) (hn _ _ rfl)
  case send t p v k h1 h2 h3 h4 h5 =>
    rw [h1] at hst; cases hst
    have hv := fun h => hn _ _ rfl (.inl ⟨h, hd⟩)
    simp only [Visible, imp_false, not_or] at hv
    refine .send h1 h2 h3 (kd_ext hk h4 (expr_target hr ha h2)) ?_
    rcases h5 with h | h | h | h | h
    · exact .inl h
    · exact .inr (.inl h)
    · exact .inr (.inr (.inl h))
    · exact .inr (.inr (.inr (.inl h)))
    · exact absurd h (not_fail hv.1)
  case announce h1 h2 =>
    rw [h1] at hst; cases hst
    have hv := fun h => hn _ _ rfl (.inl ⟨h, hd⟩)
    simp only [Visible, imp_false, not_or] at hv
    refine .announce h1 ?_
    rcases h2 with h | h | ⟨v, h, h' | h'⟩
    · exact .inl h
    · exact .inr (.inl h)
    · exact .inr (.inr ⟨v, h, .inl h'⟩)
    · exact absurd h' (not_fail hv.1)
  case assign h1 h2 => exact .assign h1 h2
  case choose h1 h2 => exact .choose h1 h2
  case assert h1 h2 => exact .assert h1 h2
  case assume h1 h2 => exact .assume h1 h2
  case ite h1 h2 => exact .ite h1 h2
  case «while» h1 h2 => exact .while h1 h2
  case enterNow h1 h2 => exact .enterNow h1 h2
  case raiseArg h1 h2 => exact .raiseArg h1 h2
  case raise h1 h2 h3 h4 => exact .raise h1 h2 h3 h4
  case sendArg h1 h2 => exact .sendArg h1 h2
  case new h1 h2 => exact .new h1 h2

/-- a step that ends in an unfinished part without visible operation touches only its machine -/
theorem quiet_step {kd S a r e r2 κ d} (h : MStep P kd S a r e r2) (hs : r2.st = .run κ d) (hd : d ≠ .done) :
    e = {} ∧ r.st ≠ .halted ∧ r2.n = r.n ∧ List.Sublist r2.b r.b ∧
      ((∃ κ', r.st = .run κ' d) ∨ (∀ κ' d', r.st ≠ .run κ' d')) ∧
      ∀ kd' S', MStep P kd' S' a r e r2 := by
  cases h
  case take h h' =>
    obtain ⟨h1, h2, h3, _⟩ := go_b h
    refine ⟨rfl, h1, (go_same h).2.1, h'.sublist, .inr ?_, fun _ _ => .take h h'⟩
    intro κ' d' hr; cases h <;> simp_all
  case idle h' h =>
    obtain ⟨h1, h2, h3, _⟩ := go_b h
    refine ⟨rfl, h1, (go_same h).2.1, by rw [h3]; exact List.Sublist.refl _, .inr ?_, fun _ _ => .idle h h'⟩
    intro κ' d' hr; cases h <;> simp_all
  case free h =>
    obtain ⟨h1, h2, h3, _⟩ := go_b h
    refine ⟨rfl, h1, (go_same h).2.1, by rw [h3]; exact List.Sublist.refl _, .inr ?_, fun _ _ => .free h⟩
    intro κ' d' hr; cases h <;> simp_all
  case act h =>
    obtain ⟨h1, h2⟩ := act_b h
    have hb : r2.b = r.b := by
      rcases h2 with ⟨h2, _⟩ | ⟨_, h2, _⟩
      · rw [h2] at hs; cases hs
      · exact h2
    cases h
    case loc h =>
      refine ⟨rfl, h1, (loc_same h).2.1, by rw [hb]; exact List.Sublist.refl _, .inl ?_, fun _ _ => .act (.loc h)⟩
      cases h
      case enterNow => simp only at hs; split at hs <;> cases hs
      all_goals first | (cases hs; done) | (cases hs; exact ⟨_, by assumption⟩)
    all_goals (simp at hs; try exact absurd hs.2.symm hd)

end P
