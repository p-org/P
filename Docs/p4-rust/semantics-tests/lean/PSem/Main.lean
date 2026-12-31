/- Theorem 1 for the concrete semantics. -/
import PSem.Theorem1
open Classical Reduction
namespace P
variable {P : Prog}

/-! ### errors -/

theorem err_left {c c1 : Cfg} {a b} (w : WF P c) (hl : (sys P).Late a c) (hab : b ≠ a)
    (h1 : Step P b c c1) (he : Err P a c1) : Err P a c := by
  have hl1 : (sys P).Late a c1 := by
    unfold Sys.Late at hl ⊢
    have : (sys P).phase a c1 = (sys P).phase a c := phase_other w h1 (Ne.symm hab)
    rw [this]; exact hl
  obtain ⟨p, r, m, rfl, hr, -, -, -⟩ := phase_late hl
  obtain ⟨_, ry, m, e, hry, hmid, hm, -⟩ := phase_late hl1
  cases e
  have hself : (c.kd p).isSome := by rw [kd_some hr]; rfl
  obtain ⟨ry', hry', he⟩ := he
  rw [hry] at hry'; cases hry'
  refine ⟨r, hr, ?_⟩
  have same : ry.σ = r.σ ∧ ({ ry with b := r.b } : Rec) = r ∧ ∀ z k, c.kd z = some k → c1.kd z = some k := by
    cases h1 with
    | @mach _ q rq e1 r1 hrq h1 hf1 =>
      have hpq : p ≠ q := fun h => hab (by rw [h])
      have fb := facts w hrq h1
      rw [app_other hpq (fun rn h => by rw [(fb.newfresh p rn h).1] at hr; cases hr) hr] at hry; cases hry
      exact ⟨by simp, by rw [pushO_b], app_kd hrq fb.kind (fun n rn h => (fb.newfresh n rn h).1)⟩
    | @net _ t rt f b' hrt hb hf1 =>
      have hkd := app_kd_eq (r1 := { rt with b := b' }) (e := { flt := some f }) hrt rfl rfl
      by_cases htp : t = p
      · subst htp
        rw [app_self] at hry; cases hry
        rw [hr] at hrt; cases hrt
        exact ⟨rfl, rfl, by rw [hkd]; exact fun _ _ h => h⟩
      · rw [app_other (Ne.symm htp) (by simp) hr] at hry; cases hry
        exact ⟨rfl, rfl, by rw [hkd]; exact fun _ _ h => h⟩
  obtain ⟨h3, h4, h5⟩ := same
  have h6 := late_err (kd := c.kd) (S := c.S) he hmid hm h5 (fun x hx => w.refsIn hr x (h3 ▸ hx)) hself
  have h7 := coderr_b h6 r.b
  rw [h4] at h7; exact .code h7

theorem err_keep {c d : Cfg} {a b} (w : WF P c) (hp : phase P a c = .post) (hab : b ≠ a)
    (h : Step P a c d) (he : Err P b c) : Err P b d := by
  obtain ⟨p, r, m, rfl, hr, hmid, hm, -⟩ := phase_late (P := P) (.inr hp)
  cases b with
  | none => exact he.elim
  | some q =>
  obtain ⟨rq, hrq, he⟩ := he
  have hqp : q ≠ p := fun h => hab (by rw [h])
  cases h with
  | @mach _ _ r' e r2 hr' h hf =>
    rw [hr] at hr'; cases hr'
    have fa := facts w hr h
    obtain ⟨_, hle⟩ := late_step (kd := c.kd) (S := c.S) h hmid hm (fun _ _ h => h) (w.refsIn hr)
      (by rw [kd_some hr]; rfl)
    refine ⟨_, app_other hqp (fun rn h => by rw [(fa.newfresh q rn h).1] at hrq; cases hrq) hrq, ?_⟩
    have h1 := merr_pushO he e.del q
    have hS : (c.app p r2 e).S = c.S := by simp only [Cfg.app, hle.sp, id]
    rw [hS]
    have hk := app_kd (c := c) (r1 := r2) (e := e) hr fa.kind (fun n rn h => (fa.newfresh n rn h).1)
    cases h1 with
    | take h1 h2 h3 h4 h5 => exact .take h1 h2 h3 h4 h5
    | code h => exact .code (coderr_kd h hk)

/-! ### leaving out an unfinished part -/

/-- `c'` is `c` without the unfinished part of `a`, which so far did nothing that others can see;
the message it took is still in the buffer. -/
def Undo : Option Addr → Cfg → Cfg → Prop
  | none, _, _ => False
  | some a, c, c' => ∃ r r', c.M a = some r ∧ c'.M a = some r' ∧ r'.kind = r.kind ∧
      r.st ≠ .halted ∧ r'.st ≠ .halted ∧ List.Sublist r.b r'.b ∧ (∀ z, z ≠ a → c'.M z = c.M z) ∧
      c'.S = c.S ∧ c'.H = c.H ∧ c'.φ = c.φ

theorem undo_one {c d : Cfg} {a} (h : Step P a c d) (hu : (sys P).Undoable a d) : Undo a d c := by
  obtain ⟨p, r, r2, κ, m, rfl, hr, rfl, hm, hs, hmd, -⟩ := undoable_step h hu
  obtain ⟨-, h1, h2, h3, -⟩ := quiet_step hm hs hmd
  refine ⟨r2, r, app_self, hr, (mstep_kind hm).symm, by rw [hs]; simp, h1, h3, ?_, rfl, by simp [Cfg.app], ?_⟩
  · intro z hz; simp only [Cfg.app, hz, ite_false, newAt]; cases c.M z <;> rfl
  · funext g; rfl

theorem Undo.trans {a} {c d e : Cfg} (h : Undo a c d) (h' : Undo a d e) : Undo a c e := by
  cases a with
  | none => exact h.elim
  | some a =>
    obtain ⟨r, r1, h1, h2, h3, h4, h5, h6, h7, h8, h9, h10⟩ := h
    obtain ⟨r1', r2, k1, k2, k3, k4, k5, k6, k7, k8, k9, k10⟩ := h'
    rw [h2] at k1; cases k1
    exact ⟨r, r2, h1, k2, k3.trans h3, h4, k5, h6.trans k6, fun z hz => (k7 z hz).trans (h7 z hz),
      k8.trans h8, k9.trans h9, k10.trans h10⟩

theorem Undo.kd {a} {c c' : Cfg} (h : Undo a c c') : c'.kd = c.kd := by
  cases a with
  | none => exact h.elim
  | some a =>
    obtain ⟨r, r1, h1, h2, h3, h4, h5, h6, h7, h8, h9, h10⟩ := h
    funext z
    by_cases hz : z = a
    · subst hz; rw [kd_some h1, kd_some h2, h3]
    · simp only [Cfg.kd, h7 z hz]

theorem undo_sim {a b} {c c' d : Cfg} (w : WF P c) (hu : Undo a c c') (hab : b ≠ a) (h : Step P b c d) :
    ∃ d', Step P b c' d' ∧ Undo a d d' := by
  have hkd := hu.kd
  cases a with
  | none => exact hu.elim
  | some p =>
  obtain ⟨r, r', h1, h2, h3, h4, h5, h6, h7, h8, h9, h10⟩ := hu
  have key : ∀ {q r1 e}, q ≠ p → (∀ rn, e.new ≠ some (p, rn)) → Undo (some p) (c.app q r1 e) (c'.app q r1 e) := by
    intro q r1 e hq hn
    refine ⟨_, _, app_other (Ne.symm hq) hn h1, app_other (Ne.symm hq) hn h2, by simp [h3], by simpa using h4,
      by simpa using h5, ?_, ?_, by simp only [Cfg.app, h8], by simp only [Cfg.app, h9], by simp only [Cfg.app, h10]⟩
    · unfold pushO; split
      · split
        · rw [push_eq h4, push_eq h5]; exact h6.append (List.Sublist.refl _)
        · exact h6
      · exact h6
    · intro z hz; simp only [Cfg.app, h7 z hz]
  cases h with
  | @mach _ q rq e r1 hrq h hf =>
    have hq : q ≠ p := fun h => hab (by rw [h])
    have fa := facts w hrq h
    refine ⟨c'.app q r1 e, .mach (by rw [h7 q hq]; exact hrq) (by rw [hkd, h8]; exact h) (by rw [h10]; exact hf), ?_⟩
    exact key hq (fun rn h => by rw [(fa.newfresh p rn h).1] at h1; cases h1)
  | @net _ t rt f b' hrt hb hf =>
    by_cases ht : t = p
    · subst ht
      rw [h1] at hrt; cases hrt
      obtain ⟨b'', k1, k2⟩ := hb.sublist h6
      refine ⟨_, .net h2 k1 (by rw [h10]; exact hf), _, _, app_self, app_self, h3, h4, h5, k2, ?_,
        by simp only [Cfg.app, h8], by simp only [Cfg.app, h9], by simp only [Cfg.app, h10]⟩
      intro z hz; simp only [Cfg.app, h7 z hz, hz, ite_false]
    · exact ⟨_, .net (by rw [h7 t ht]; exact hrt) hb (by rw [h10]; exact hf), key ht (by simp)⟩

theorem undo_err {a b} {c c' : Cfg} (hu : Undo a c c') (hab : b ≠ a) (h : Err P b c) : Err P b c' := by
  have hkd := hu.kd
  cases a with
  | none => exact hu.elim
  | some p =>
  cases b with
  | none => exact h.elim
  | some q =>
  obtain ⟨r, r', h1, h2, h3, h4, h5, h6, h7, h8, h9, h10⟩ := hu
  obtain ⟨rq, hrq, h⟩ := h
  exact ⟨rq, by rw [h7 q (fun h => hab (by rw [h]))]; exact hrq, by rw [hkd, h8]; exact h⟩

/-! ### `Le` -/

theorem le_phase {c c' : Cfg} (a) (h : Le P c c') : phase P a c' = phase P a c := by
  cases a with
  | none => rfl
  | some a =>
    cases hr : c.M a with
    | none => simp only [phase, hr, h.none hr]
    | some r =>
      obtain ⟨r', h1, h2⟩ := h.some hr
      rw [phase_some hr, phase_some h1, h.kd]
      have h3 := h2.1
      generalize r'.b = b at h3
      subst h3; rfl

theorem le_sim {a} {c c' d : Cfg} (h : Le P c c') (s : Step P a c d) : ∃ d', Step P a c' d' ∧ Le P d d' := by
  cases s with
  | @mach _ p r e r2 hr s hf =>
    obtain ⟨r', h1, h2⟩ := h.some hr
    obtain ⟨r2', h3, h4⟩ := mstep_rel s h2
    refine ⟨_, .mach h1 (by rw [h.kd, h.S]; exact h3) (fun f hf' => ?_), h.app h4 e⟩
    have := h.φ f; have := hf f hf'; omega
  | @net _ t r f b' hr hb hf =>
    obtain ⟨r', h1, h2, h3⟩ := h.some hr
    obtain ⟨b'', h4, h5⟩ := hb.sim h3
    refine ⟨_, .net h1 h4 (by have := h.φ f; omega), h.app ⟨?_, h5⟩ _⟩
    show ({ r' with b := b'' } : Rec) = { r with b := b'' }
    rw [h2]

theorem le_err {a} {c c' : Cfg} (h : Le P c c') (he : Err P a c) : Err P a c' := by
  cases a with
  | none => exact he.elim
  | some a =>
    obtain ⟨r, hr, he⟩ := he
    obtain ⟨r', h1, h2⟩ := h.some hr
    exact ⟨r', h1, by rw [h.kd, h.S]; exact merr_rel he h2⟩

/-! ### every part ends -/

/-- a machine past its non-moving step can go on, or fails -/
theorem progress {c : Cfg} {a} (w : WF P c) (hp : phase P a c = .post) :
    (∃ d, Step P a c d) ∨ Err P a c := by
  obtain ⟨p, r, m, rfl, hr, ⟨κ, hst, hn⟩, hm, h⟩ := phase_late (P := P) (.inr hp)
  have hm : m = .done := by rw [hp] at h; cases m <;> simp [Mode.phase] at h ⊢
  subst hm
  have go : ∀ {e r2}, Act P c.kd c.S p r e r2 → e.flt = none → (∃ d, Step P (some p) c d) ∨ Err P (some p) c :=
    fun h he => .inl ⟨_, .mach hr (.act h) (by simp [he])⟩
  have bad : CodeErr P c.kd c.S p r → (∃ d, Step P (some p) c d) ∨ Err P (some p) c :=
    fun h => .inr ⟨r, hr, .code h⟩
  cases κ with
  | nil => exact go (.loc (.endSeg hst)) rfl
  | cons s κ =>
  have hn := hn s κ rfl
  cases s with
  | assign x e =>
    cases h : e.ev p r.σ with
    | none => exact bad (.assign hst h)
    | some v => exact go (.loc (.assign hst h)) rfl
  | choose x e =>
    cases h : e.ev p r.σ with
    | none => exact bad (.choose hst (.inl h))
    | some vs =>
      cases vs with
      | nil => exact bad (.choose hst (.inr h))
      | cons v vs => exact go (.loc (.choose hst h (List.mem_cons_self))) rfl
  | assert e =>
    by_cases h : e p r.σ = some true
    · exact go (.loc (.assert hst h)) rfl
    · exact bad (.assert hst h)
  | assume e => exact absurd (.inr ⟨⟨e, rfl⟩, rfl⟩) hn
  | assertS e => exact absurd (.inl ⟨trivial, by simp⟩) hn
  | assumeS e => exact absurd (.inl ⟨trivial, by simp⟩) hn
  | ite e s1 s2 =>
    cases h : e p r.σ with
    | none => exact bad (.ite hst h)
    | some b => exact go (.loc (.ite hst h)) rfl
  | «while» e s1 =>
    cases h : e p r.σ with
    | none => exact bad (.while hst h)
    | some b =>
      cases b with
      | true => exact go (.loc (.whileT hst h)) rfl
      | false => exact go (.loc (.whileF hst h)) rfl
  | send et ev e =>
    by_cases h1 : ∃ t q, et.ev p r.σ = some (.ref t q)
    · obtain ⟨t, q, h1⟩ := h1
      cases h2 : e.ev p r.σ with
      | none => exact bad (.sendArg hst (.inr h2))
      | some v =>
        obtain ⟨k, hk⟩ := Option.isSome_iff_exists.1
          (expr_target (w.refsIn hr) (by rw [kd_some hr]; rfl) h1)
        by_cases h3 : (P.kind r.kind).snd ev = false ∨ q ev = false ∨ (P.kind k).recv ev = false ∨
            P.fits ev v = false ∨ SpecFail P c.S r.kind ev v
        · exact bad (.send hst h1 h2 hk h3)
        · simp only [not_or, Bool.not_eq_false] at h3
          obtain ⟨h3, h4, h5, h6, h7⟩ := h3
          by_cases hs : split P k
          · exact go (.sendSplit hst h1 h2 hk h3 h4 h5 h6 h7 hs) rfl
          · exact go (.send hst h1 h2 hk h3 h4 h5 h6 h7 hs) rfl
    · exact bad (.sendArg hst (.inl (fun t q h => h1 ⟨t, q, h⟩)))
  | announce ev e =>
    cases h2 : e.ev p r.σ with
    | none => exact bad (.announce hst (.inl h2))
    | some v =>
      by_cases h3 : (P.kind r.kind).snd ev = false
      · exact bad (.announce hst (.inr (.inl h3)))
      by_cases h4 : P.fits ev v = false ∨ SpecFail P c.S r.kind ev v
      · exact bad (.announce hst (.inr (.inr ⟨v, h2, h4⟩)))
      simp only [not_or, Bool.not_eq_false] at h3 h4
      exact go (.announce hst h2 h3 h4.1 h4.2) rfl
  | new x k e =>
    cases h2 : e.ev p r.σ with
    | none => exact bad (.new hst (.inl h2))
    | some v =>
      cases h3 : (P.kind r.kind).creates k with
      | false => exact bad (.new hst (.inr h3))
      | true => exact go (.new hst h2 h3) rfl
  | goto q e => exact go (.loc (.goto hst)) rfl
  | raise ev e =>
    cases h : e.ev p r.σ with
    | none => exact bad (.raiseArg hst h)
    | some v =>
      cases h1 : (P.kind r.kind).on r.q ev with
      | some y => obtain ⟨x, s⟩ := y; exact go (.loc (.raiseOn hst h h1)) rfl
      | none =>
        cases h2 : (P.kind r.kind).ignore r.q ev with
        | true => exact go (.loc (.raiseIgnore hst h h1 h2)) rfl
        | false =>
          by_cases h3 : ev ≠ haltEv ∨ (P.kind r.kind).defer r.q ev = true
          · exact bad (.raise hst h1 h2 h3)
          · simp only [not_or, Bool.not_eq_true, ne_eq, not_not] at h3
            exact go (.loc (.raiseHalt hst h h1 h2 h3.2 h3.1)) rfl
  | halt => exact go (.loc (.halt hst)) rfl
  | receive cs id => exact go (.loc (.receive hst)) rfl
  | fin => exact go (.loc (.fin hst)) rfl
  | enterNow q e =>
    cases h : e.ev p r.σ with
    | none => exact bad (.enterNow hst h)
    | some v =>
      by_cases h1 : (P.kind r.kind).entry q = none ∨ (P.kind r.kind).own q = true
      · exact go (.loc (.enterNow hst h h1)) rfl
      · simp only [not_or, Bool.not_eq_true] at h1
        obtain ⟨⟨x, s⟩, h2⟩ := Option.ne_none_iff_exists'.1 h1.1
        exact go (.loc (.enterIn hst h h2 h1.2)) rfl
  | haltNow => exact go (.loc (.haltNow hst)) rfl

/-- **Every segment ends**: no machine can take infinitely many steps alone without coming to a
stop, from any reachable configuration. -/
def SegmentsEnd (P : Prog) (c0 : Cfg) : Prop :=
  ∀ c a, (sys P).Reach c0 c → _root_.Acc (fun d' d => Step P a d d' ∧ phase P a d' ≠ .stop) c

theorem pre_from {a} {c d : Cfg} (h : Step P a c d) (hp : phase P a d = .pre) : ¬ (sys P).Late a c := by
  intro hl
  obtain ⟨p, r, r2, κ, m, rfl, hr, rfl, hm, hs, hmd, hph⟩ := undoable_step h (.inl hp)
  have hfr : m = .fresh := by rw [hp] at hph; cases m <;> simp [Mode.phase] at hph ⊢
  subst hfr
  obtain ⟨_, r', d, e, hr', ⟨κ', hs', -⟩, hd, -⟩ := phase_late hl
  cases e; rw [hr] at hr'; cases hr'
  rcases (quiet_step hm hs hmd).2.2.2.2.1 with ⟨κ2, h⟩ | h
  · rw [hs'] at h; cases h; exact hd rfl
  · exact h _ _ hs'

theorem tent_from {a} {c d : Cfg} (h : Step P a c d) (hp : phase P a d = .tent) : phase P a c ≠ .post := by
  intro hl
  obtain ⟨p, r, r2, κ, m, rfl, hr, rfl, hm, hs, hmd, hph⟩ := undoable_step h (.inr hp)
  have hfr : m = .idle := by rw [hp] at hph; cases m <;> simp [Mode.phase] at hph ⊢
  subst hfr
  obtain ⟨_, r', d, e, hr', ⟨κ', hs', -⟩, hd, h'⟩ := phase_late (P := P) (a := some p) (.inr hl)
  cases e; rw [hr] at hr'; cases hr'
  rcases (quiet_step hm hs hmd).2.2.2.2.1 with ⟨κ2, h⟩ | h
  · rw [hs'] at h; cases h; rw [hl] at h'; cases h'
  · exact h _ _ hs'

theorem ends {a} {c : Cfg} (w : WF P c) (hp : phase P a c = .post)
    (ha : _root_.Acc (fun d' d => Step P a d d' ∧ phase P a d' ≠ .stop) c) :
    ∃ k d, (sys P).Solo a k c d ∧ (phase P a d = .stop ∨ Err P a d) := by
  induction ha with
  | intro c _ ih =>
    rcases progress w hp with ⟨d, h⟩ | h
    · by_cases hs : phase P a d = .stop
      · exact ⟨1, d, .cons h (.inl rfl) (.nil _), .inl hs⟩
      · have hp' : phase P a d = .post := by
          cases hq : phase P a d with
          | stop => exact absurd hq hs
          | pre => exact absurd (.inr hp) (pre_from h hq)
          | tent => exact absurd hp (tent_from h hq)
          | post => rfl
        obtain ⟨k, e, h1, h2⟩ := ih d ⟨h, hs⟩ (w.step h) hp'
        exact ⟨k+1, e, .cons h (.inr hs) h1, h2⟩
    · exact ⟨0, c, .nil _, .inr h⟩

/-! ### Theorem 1 -/

/-- the concrete semantics satisfies the hypotheses of the reduction theorem -/
theorem reducible {c0 : Cfg} (hend : SegmentsEnd P c0) :
    Reducible (sys P) (fun c => WF P c ∧ (sys P).Reach c0 c) (Le P) Undo where
  inv_step := fun ⟨w, n, r⟩ s => ⟨w.step s, n+1, r.snoc trivial s⟩
  phase_other := fun ⟨w, _⟩ s h => phase_other w s h
  pre_from := fun _ s h => pre_from s h
  tent_from := fun _ s h => tent_from s h
  right := fun ⟨w, _⟩ s hp hb s' => move_right w s hp hb s'
  left := fun ⟨w, _⟩ hl hb s s' => move_left w hl hb s s'
  err_left := fun ⟨w, _⟩ hl hb s h => err_left w hl hb s h
  err_keep := fun ⟨w, _⟩ hp hb s h => err_keep w hp hb s h
  undo_base := fun _ s hu _ => undo_one s hu
  undo_step := fun _ s hu _ h => (undo_one s hu).trans h
  undo_sim := fun ⟨w, _⟩ _ hu hb s => undo_sim w hu hb s
  undo_err := fun _ _ hu hb h => undo_err hu hb h
  le_refl := Le.refl
  le_trans := Le.trans
  le_phase := fun a h => le_phase a h
  le_sim := fun h s => le_sim h s
  le_err := fun h he => le_err h he
  ends := fun ⟨w, r⟩ hp => ends w hp (hend _ _ r)

/-- no machine has status `run` or `put` -/
def Quiet (c : Cfg) : Prop :=
  ∀ a r, c.M a = some r → (∀ κ d, r.st ≠ .run κ d) ∧ (∀ m t κ, r.st ≠ .put m t κ)

theorem Quiet.allStop {c : Cfg} (h : Quiet c) : (sys P).AllStop c := by
  intro a
  cases a with
  | none => rfl
  | some a =>
    show phase P (some a) c = .stop
    cases hr : c.M a with
    | none => simp only [phase, hr]
    | some r =>
      rw [phase_some hr]
      have := (h a r hr).1
      unfold phaseR; split
      · next h' => exact absurd h' (this _ _)
      · next h' => exact absurd h' (this _ _)
      · rfl

/-- No required step is possible (A6).  A machine stopped at a false `assume` has status `run`:
that run is discarded and is not an end point. -/
def EndPoint (P : Prog) (c : Cfg) : Prop :=
  Quiet c ∧ ∀ a r, c.M a = some r →
    (∀ v, r.st ≠ .enter v) ∧
    (∀ m b', ¬ CanTake (P.kind r.kind).buf (Acc P r) r.b m b') ∧
    ((∀ m ∈ r.b, ¬ Acc P r m) → ∀ r', ¬ Go P a r .idle r') ∧
    (r.st = .ready → ∀ g s, (g, true, s) ∈ (P.kind r.kind).act r.q → g a r.σ ≠ some true)

theorem BufEq.symm {β : Buf} {b c : List Msg} (h : BufEq β b c) : BufEq β c b := by
  cases β
  · exact List.Perm.symm h
  · intro a; exact (h a).symm
  · exact Eq.symm h

theorem EndPoint.le {c c' : Cfg} (h : EndPoint P c) (l : Le P c c') : EndPoint P c' := by
  have back : ∀ a r', c'.M a = some r' → ∃ r, c.M a = some r ∧ RecEq P r r' := by
    intro a r' h'
    cases hr : c.M a with
    | none => rw [l.none hr] at h'; cases h'
    | some r => obtain ⟨r1, h1, h2⟩ := l.some hr; rw [h'] at h1; cases h1; exact ⟨r, rfl, h2⟩
  refine ⟨fun a r' h' => ?_, fun a r' h' => ?_⟩
  · obtain ⟨r, hr, he⟩ := back a r' h'
    rw [he.st]; exact h.1 a r hr
  · obtain ⟨r, hr, he, hb⟩ := back a r' h'
    obtain ⟨h1, h2, h3, h4⟩ := h.2 a r hr
    generalize r'.b = b' at he hb
    subst he
    refine ⟨h1, ?_, ?_, h4⟩
    · intro m b1 ht
      obtain ⟨c1, h5, _⟩ := ht.sim hb.symm
      exact h2 m c1 h5
    · intro hacc r2 hg
      exact h3 (fun m hm => hacc m (hb.mem.1 hm)) _ ((go_b hg).2.2.2 r.b)

/-- **Theorem 1.**  Let `c0` be a well-formed configuration in which every machine is at a stop.
If every segment ends, then running one machine at a time from stop to stop
(1) reaches every reachable quiet configuration, up to `Le`: the same machines, buffers up to the
    order their kind can see, specs, order of visible entries of `H`, and crashes left; at least as
    many losses and duplications left;
(2) fails if and only if some run fails;
(3) reaches every end point, up to `Le`. -/
theorem theorem1 {c0 : Cfg} (w : WF P c0) (h0 : (sys P).AllStop c0) (hend : SegmentsEnd P c0) :
    (∀ c, (sys P).Reach c0 c → Quiet c → ∃ c', (sys P).Bigs c0 c' ∧ Le P c c') ∧
    ((∃ c a, (sys P).Reach c0 c ∧ Err P a c) ↔ ∃ c, (sys P).Bigs c0 c ∧ (sys P).BigErr c) ∧
    (∀ c, (sys P).Reach c0 c → EndPoint P c → ∃ c', (sys P).Bigs c0 c' ∧ Le P c c' ∧ EndPoint P c') := by
  have R := (reducible hend).reduction ⟨w, 0, .nil _⟩ h0
  refine ⟨fun c h hq => R.1 c h hq.allStop, R.2, fun c h he => ?_⟩
  obtain ⟨c', h1, h2⟩ := R.1 c h he.1.allStop
  exact ⟨c', h1, h2, he.le h2⟩

/-- The configuration before the setup code runs: only `ε` exists.  Its kind `k` holds the setup code
as the entry code of its start state. -/
noncomputable def initial (P : Prog) (k : Kind) (S : Sigma) (φ : Fault → Nat) : Cfg :=
  ⟨fun a => if a = [] then some (mkNew P k .unit) else none, S, [], φ⟩

theorem initial_wf (k S φ) : WF P (initial P k S φ) := by
  have at' : ∀ {a r}, (initial P k S φ).M a = some r → a = [] ∧ r = mkNew P k .unit := by
    intro a r h
    simp only [initial] at h
    split at h
    · next h' => cases h; exact ⟨h', rfl⟩
    · cases h
  refine ⟨?_, ?_, ?_, ?_, ?_⟩
  · intro a r h x hx
    obtain ⟨_, h2⟩ := at' h
    subst h2; exact (mkNew_has hx).elim
  · intro a r n _ _; simp [initial]
  · intro a n _ _; simp [initial]
  · intro a r m t κ h hs
    obtain ⟨_, h2⟩ := at' h
    subst h2
    rcases mkNew_st (P := P) (k := k) (v := .unit) with h | h <;> rw [h] at hs <;> cases hs
  · intro a r h _
    obtain ⟨_, h2⟩ := at' h
    subst h2
    rcases mkNew_st (P := P) (k := k) (v := .unit) with h | h <;> rw [h] <;> exact trivial

theorem WF.reach {c d : Cfg} (w : WF P c) (h : (sys P).Reach c d) : WF P d := by
  obtain ⟨n, h⟩ := h
  induction h with
  | nil => exact w
  | cons _ s _ ih => exact ih (w.step s)

/-- Theorem 1 for a whole test: `Γ₀` is what the setup code leaves when it has run alone. -/
theorem theorem1_test {k S φ k' Γ₀} (hs : (sys P).Solo (some []) k' (initial P k S φ) Γ₀)
    (h0 : (sys P).AllStop Γ₀) (hend : SegmentsEnd P Γ₀) :
    (∀ c, (sys P).Reach Γ₀ c → Quiet c → ∃ c', (sys P).Bigs Γ₀ c' ∧ Le P c c') ∧
    ((∃ c a, (sys P).Reach Γ₀ c ∧ Err P a c) ↔ ∃ c, (sys P).Bigs Γ₀ c ∧ (sys P).BigErr c) ∧
    (∀ c, (sys P).Reach Γ₀ c → EndPoint P c → ∃ c', (sys P).Bigs Γ₀ c' ∧ Le P c c' ∧ EndPoint P c') :=
  theorem1 ((initial_wf k S φ).reach ⟨_, Reducible.solo_run hs⟩) h0 hend

end P
#print axioms P.theorem1
#print axioms P.theorem1_test
