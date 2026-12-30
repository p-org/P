/- The commutation facts of C2 for the concrete semantics, and Theorem 1. -/
import PSem.Config
open Classical Reduction
namespace P
variable {P : Prog}

theorem app_at {c : Cfg} {p r e z r'} (h : (c.app p r e).M z = some r') :
    ∃ r0, r' = pushO e.del z r0 ∧ ((z = p ∧ r0 = r) ∨ (z ≠ p ∧ e.new = some (z, r0)) ∨
      (z ≠ p ∧ (∀ rn, e.new ≠ some (z, rn)) ∧ c.M z = some r0)) := by
  simp only [Cfg.app, Option.map_eq_some_iff] at h
  obtain ⟨r0, h, h'⟩ := h
  refine ⟨r0, h'.symm, ?_⟩
  by_cases hz : z = p
  · simp only [hz, ite_true] at h; cases h; exact .inl ⟨hz, rfl⟩
  · simp only [hz, ite_false] at h
    unfold newAt at h
    split at h
    · next n rn hn =>
      split at h
      · next hz' => cases h; subst hz'; exact .inr (.inl ⟨hz, hn⟩)
      · next hz' =>
        refine .inr (.inr ⟨hz, ?_, h⟩)
        intro rn' e; rw [hn] at e; cases e; exact hz' rfl
    · next hn => exact .inr (.inr ⟨hz, by simp [hn], h⟩)

theorem app_self {c : Cfg} {p r e} : (c.app p r e).M p = some (pushO e.del p r) := by
  simp [Cfg.app]

theorem app_other {c : Cfg} {p r e z r0} (hz : z ≠ p) (hn : ∀ rn, e.new ≠ some (z, rn))
    (h : c.M z = some r0) : (c.app p r e).M z = some (pushO e.del z r0) := by
  simp only [Cfg.app, hz, ite_false]
  have : newAt e.new z (c.M z) = c.M z := by
    unfold newAt; split
    · next n rn hn' =>
      rw [ite_eq_right]; intro h'; subst h'; exact hn _ hn'
    · rfl
  rw [this, h]; rfl

theorem kd_some {c : Cfg} {a r} (h : c.M a = some r) : c.kd a = some r.kind := by simp [Cfg.kd, h]
theorem kd_isSome {c : Cfg} {a} (h : (c.kd a).isSome) : ∃ r, c.M a = some r := by
  unfold Cfg.kd at h
  cases h' : c.M a with
  | none => simp [h'] at h
  | some r => exact ⟨r, rfl⟩

theorem app_kd {c : Cfg} {p r r1 e} (hr : c.M p = some r) (hk : r1.kind = r.kind)
    (hn : ∀ n rn, e.new = some (n, rn) → c.M n = none) :
    ∀ z k, c.kd z = some k → (c.app p r1 e).kd z = some k := by
  intro z k h
  obtain ⟨r0, h0⟩ := kd_isSome (by rw [h]; rfl)
  by_cases hz : z = p
  · subst hz
    rw [kd_some app_self]; rw [kd_some hr] at h; simp [hk, ← h]
  · rw [kd_some (app_other hz (fun rn e' => by rw [hn _ _ e'] at h0; cases h0) h0)]
    rw [kd_some h0] at h; simpa using h

theorem app_kd_eq {c : Cfg} {p r r1 e} (hr : c.M p = some r) (hk : r1.kind = r.kind)
    (hn : e.new = none) : (c.app p r1 e).kd = c.kd := by
  funext z
  cases h : c.kd z with
  | some k => exact app_kd hr hk (by simp [hn]) z k h
  | none =>
    cases h' : (c.app p r1 e).M z with
    | none => simp [Cfg.kd, h']
    | some r' =>
      obtain ⟨r0, _, h1 | h1 | h1⟩ := app_at h'
      · rw [h1.1, kd_some hr] at h; cases h
      · rw [hn] at h1; cases h1.2
      · rw [kd_some h1.2.2] at h; cases h

theorem pushO_has {d z r x} (h : RecHas (pushO d z r) x) :
    RecHas r x ∨ ∃ m, d = some (m, z) ∧ m.val.has x := by
  unfold pushO at h
  split at h
  · next m t =>
    split at h
    · next hz =>
      subst hz
      by_cases hs : r.st = .halted
      · rw [push_halted hs] at h; exact .inl h
      · rw [push_eq hs] at h
        rcases h with h | ⟨y, hy, h⟩ | h | h
        · exact .inl (.inl h)
        · rcases List.mem_append.1 hy with hy | hy
          · exact .inl (.inr (.inl ⟨y, hy, h⟩))
          · rw [List.mem_singleton] at hy; subst hy; exact .inr ⟨y, rfl, h⟩
        · exact .inl (.inr (.inr (.inl h)))
        · exact .inl (.inr (.inr (.inr h)))
    · exact .inl h
  · exact .inl h

/-- what a step from a well-formed configuration does -/
structure Facts (P : Prog) (c : Cfg) (a : Addr) (r r2 : Rec) (e : Eff) : Prop where
  kind : r2.kind = r.kind
  newfresh : ∀ n rn, e.new = some (n, rn) → c.M n = none ∧ n ≠ a ∧ n = r.n :: a
  del : ∀ m t, e.del = some (m, t) → m.src = a ∧ ∃ k, c.kd t = some k
  hist : ∀ x ∈ e.hist, x.src = a

theorem facts {c : Cfg} (w : WF P c) {a r e r2} (hr : c.M a = some r) (h : MStep P c.kd c.S a r e r2) :
    Facts P c a r r2 e := by
  obtain ⟨h1, h2, h3, h4, h5, h6⟩ := mstep_has h
  refine ⟨mstep_kind h, ?_, ?_, h6⟩
  · intro n rn e'
    obtain ⟨h7, _⟩ := h3 n rn e'
    refine ⟨?_, ?_, h7⟩
    · rw [h7]; exact w.fresh a r r.n hr (Nat.le_refl _)
    · rw [h7]; intro h; have := congrArg List.length h; simp at this
  · intro m t e'
    obtain ⟨h7, h8, h9⟩ := h2 m t e'
    constructor
    · rcases h7 with ⟨κ, h7⟩ | h7
      · exact w.putsrc a r m t κ hr h7
      · exact h7
    · rcases h8 with ⟨κ, h8⟩ | h8
      · obtain ⟨r', hr'⟩ := kd_isSome (w.refs a r hr t (.inr (.inr (.inl (by rw [h8]; exact .inl rfl)))))
        exact ⟨_, kd_some hr'⟩
      · exact h8

theorem netb_mem {f b b'} (h : NetB f b b') {m} (hm : m ∈ b') : m ∈ b := by
  cases h
  · simp at hm ⊢; rcases hm with h | h <;> simp [h]
  · simp at hm ⊢; rcases hm with h | h | h | h | h <;> simp [h]

theorem WF.step {c d : Cfg} {a} (w : WF P c) (h : Step P a c d) : WF P d := by
  cases h
  case net t r f b' hb hr hf =>
    have hk : (c.app t { r with b := b' } { flt := some f }).kd = c.kd := app_kd_eq hr rfl rfl
    have back : ∀ z r', (c.app t { r with b := b' } { flt := some f }).M z = some r' →
        ∃ r0, c.M z = some r0 ∧ r'.σ = r0.σ ∧ r'.st = r0.st ∧ r'.i = r0.i ∧ r'.n = r0.n ∧ r'.kind = r0.kind ∧
          ∀ m ∈ r'.b, m ∈ r0.b := by
      intro z r' h
      obtain ⟨r0, h0, h1 | h1 | h1⟩ := app_at h
      · obtain ⟨h1, h2⟩ := h1
        subst h1; subst h2; subst h0
        exact ⟨r, hr, rfl, rfl, rfl, rfl, rfl, fun m hm => netb_mem hb hm⟩
      · cases h1.2
      · subst h0; exact ⟨_, h1.2.2, rfl, rfl, rfl, rfl, rfl, fun m hm => hm⟩
    have backn : ∀ z, c.M z = none → (c.app t { r with b := b' } { flt := some f }).M z = none := by
      intro z h
      cases h' : (c.app t { r with b := b' } { flt := some f }).M z with
      | none => rfl
      | some r' => obtain ⟨r0, h0, _⟩ := back z r' h'; rw [h] at h0; cases h0
    refine ⟨?_, ?_, ?_, ?_, ?_⟩
    · intro z r' h x hx
      obtain ⟨r0, h0, h1, h2, h3, h4, h5, h6⟩ := back z r' h
      rw [hk]
      refine w.refs z r0 h0 x ?_
      rcases hx with hx | ⟨m, hm, hx⟩ | hx | hx
      · exact .inl (h1 ▸ hx)
      · exact .inr (.inl ⟨m, h6 m hm, hx⟩)
      · exact .inr (.inr (.inl (h2 ▸ hx)))
      · exact .inr (.inr (.inr (h3 ▸ hx)))
    · intro z r' n h hn
      obtain ⟨r0, h0, h1, h2, h3, h4, h5, h6⟩ := back z r' h
      exact backn _ (w.fresh z r0 n h0 (h4 ▸ hn))
    · intro z n hz h
      refine backn _ (w.fresh' z n hz ?_)
      cases h' : c.M z with
      | none => rfl
      | some r0 =>
        have := kd_some h'
        rw [← hk] at this; simp [Cfg.kd, h] at this
    · intro z r' m t' κ h hs
      obtain ⟨r0, h0, h1, h2, h3, h4, h5, h6⟩ := back z r' h
      exact w.putsrc z r0 m t' κ h0 (h2 ▸ hs)
    · intro z r' h hc
      obtain ⟨r0, h0, h1, h2, h3, h4, h5, h6⟩ := back z r' h
      rw [h2]; rw [h5] at hc; exact w.noidle z r0 h0 hc
  case mach a r e r2 hr h hf =>
    have fa := facts w hr h
    obtain ⟨h1, h2, h3, h4, h5, h6⟩ := mstep_has h
    have ext := app_kd (c := c) (r1 := r2) (e := e) hr fa.kind (fun n rn h => (fa.newfresh n rn h).1)
    have exts : ∀ z, (c.kd z).isSome → ((c.app a r2 e).kd z).isSome := by
      intro z hz
      obtain ⟨k, hk⟩ := Option.isSome_iff_exists.1 hz
      rw [ext z k hk]; rfl
    have ha : ((c.app a r2 e).kd a).isSome := exts a (by rw [kd_some hr]; rfl)
    have old : ∀ x, RecHas r x ∨ x = a → ((c.app a r2 e).kd x).isSome := by
      rintro x (hx | hx)
      · exact exts x (w.refs a r hr x hx)
      · subst hx; exact ha
    have newin : ∀ n rn, e.new = some (n, rn) → ((c.app a r2 e).kd n).isSome := by
      intro n rn h
      have : (c.app a r2 e).M n = some (pushO e.del n rn) := by
        simp [Cfg.app, newAt, h, (fa.newfresh n rn h).2.1]
      rw [kd_some this]; rfl
    refine ⟨?_, ?_, ?_, ?_, ?_⟩
    · intro z r' h x hx
      obtain ⟨r0, h0, h7⟩ := app_at h
      subst h0
      rcases pushO_has hx with hx | ⟨m, hd, hx⟩
      · rcases h7 with ⟨h7, h8⟩ | ⟨h7, h8⟩ | ⟨h7, h8, h9⟩
        · subst h8
          rcases h1 x hx with h | h | ⟨rn, h⟩
          · exact old x (.inl h)
          · exact old x (.inr h)
          · exact newin x rn h
        · obtain ⟨_, _, k, v, h9, h10⟩ := h3 z r0 h8
          rw [h9] at hx; exact old x (h10 x (mkNew_has hx))
        · exact exts x (w.refs z r0 h9 x hx)
      · exact old x ((h2 m z hd).2.2 x hx)
    · intro z r' n h hn
      obtain ⟨r0, h0, h7⟩ := app_at h
      subst h0; rw [pushO_n] at hn
      cases h' : (c.app a r2 e).M (n :: z) with
      | none => rfl
      | some r3 =>
        exfalso
        obtain ⟨r4, _, h8⟩ := app_at h'
        rcases h7 with ⟨h7, h9⟩ | ⟨h7, h9⟩ | ⟨h7, h9, h10⟩
        · subst h7; subst h9
          rcases h8 with ⟨h8, _⟩ | ⟨_, h8⟩ | ⟨_, h8, h10⟩
          · have := congrArg List.length h8; simp at this
          · obtain ⟨h11, h12, _⟩ := h3 _ _ h8
            simp at h11; omega
          · cases he : e.new with
            | none => rw [h4 he] at hn; rw [w.fresh _ r n hr hn] at h10; cases h10
            | some x =>
              obtain ⟨n', rn⟩ := x
              rw [w.fresh _ r n hr (by have := (h3 _ _ he).2.1; omega)] at h10; cases h10
        · have hz : c.M z = none := (fa.newfresh z r0 h9).1
          have hz' : z ≠ [] := by rw [(fa.newfresh z r0 h9).2.2]; simp
          rcases h8 with ⟨h8, _⟩ | ⟨_, h8⟩ | ⟨_, h8, h10⟩
          · rw [← h8, w.fresh' z n hz' hz] at hr; cases hr
          · rw [h9] at h8; simp at h8
          · rw [w.fresh' z n hz' hz] at h10; cases h10
        · have hz := w.fresh z r0 n h10 hn
          rcases h8 with ⟨h8, _⟩ | ⟨_, h8⟩ | ⟨_, h8, h11⟩
          · rw [← h8, hz] at hr; cases hr
          · have := (fa.newfresh _ _ h8).2.2
            simp at this; exact h7 this.2
          · rw [hz] at h11; cases h11
    · intro z n hz h
      have hz0 : c.M z = none := by
        cases h' : c.M z with
        | none => rfl
        | some r0 => have := ext z _ (kd_some h'); simp [Cfg.kd, h] at this
      have hz1 := w.fresh' z n hz hz0
      cases h' : (c.app a r2 e).M (n :: z) with
      | none => rfl
      | some r3 =>
        exfalso
        obtain ⟨r4, _, h8⟩ := app_at h'
        rcases h8 with ⟨h8, _⟩ | ⟨_, h8⟩ | ⟨_, h8, h11⟩
        · rw [← h8, hz1] at hr; cases hr
        · have := (fa.newfresh _ _ h8).2.2
          simp at this; rw [this.2, hr] at hz0; cases hz0
        · rw [hz1] at h11; cases h11
    · intro z r' m t κ h hs
      obtain ⟨r0, h0, h7⟩ := app_at h
      subst h0; rw [pushO_st] at hs
      rcases h7 with ⟨h7, h9⟩ | ⟨h7, h9⟩ | ⟨h7, h9, h10⟩
      · subst h9; rw [h7]; exact (h5 m t κ hs).1
      · obtain ⟨_, _, k, v, h10, _⟩ := h3 z r0 h9
        rw [h10] at hs
        rcases mkNew_st (P := P) (k := k) (v := v) with h | h <;> rw [h] at hs <;> cases hs
      · exact w.putsrc z r0 m t κ h10 hs
    · intro z r' h' hc
      obtain ⟨r0, h0, h7⟩ := app_at h'
      subst h0; rw [pushO_st]; rw [pushO_kind] at hc
      rcases h7 with ⟨h7, h9⟩ | ⟨h7, h9⟩ | ⟨h7, h9, h10⟩
      · subst h9; rw [fa.kind] at hc; exact mstep_noidle h hc (w.noidle a r hr hc)
      · obtain ⟨_, _, k, v, h10, _⟩ := h3 z r0 h9
        rw [h10]
        rcases mkNew_st (P := P) (k := k) (v := v) with h | h <;> rw [h] <;> exact trivial
      · exact w.noidle z r0 h10 hc

end P
