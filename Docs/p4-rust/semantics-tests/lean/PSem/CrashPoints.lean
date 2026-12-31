/- Where a checker has to offer a crash (C1, "Crash points"). -/
import PSem.Main
open Classical Reduction

namespace Reduction.Sys
variable {Cfg Thr : Type} {S : Sys Cfg Thr}

theorem Run.append {A : Thr → Prop} {n m c d e} (h : S.Run A n c d) (h' : S.Run A m d e) :
    ∃ k, S.Run A k c e := by
  induction h with
  | nil => exact ⟨m, h'⟩
  | cons ha s _ ih => obtain ⟨k, r⟩ := ih h'; exact ⟨k+1, .cons ha s r⟩

/-- cut a run of one thread at its first stop -/
theorem Run.cut {a n c d} (h : S.Run (· = a) n c d) :
    (∃ k, S.Solo a k c d ∧ (k = 0 ∨ S.phase a d ≠ .stop)) ∨
    ∃ k m c', S.Solo a (k+1) c c' ∧ S.phase a c' = .stop ∧ m < n ∧ S.Run (· = a) m c' d := by
  induction h with
  | nil c => exact .inl ⟨0, .nil _, .inl rfl⟩
  | @cons n b c c1 d hb s r ih =>
    subst hb
    by_cases hs : S.phase b c1 = .stop
    · exact .inr ⟨0, n, c1, .cons s (.inl rfl) (.nil _), hs, by omega, r⟩
    · rcases ih with ⟨k, so, h⟩ | ⟨k, m, c', so, h, hm, r'⟩
      · refine .inl ⟨k+1, .cons s (.inr hs) so, .inr ?_⟩
        rcases h with h | h
        · subst h; cases so; exact hs
        · exact h
      · exact .inr ⟨k+1, m, c', .cons s (.inr hs) so, h, by omega, r'⟩

theorem Run.bigs {a n c d} (h : S.Run (· = a) n c d) (hd : S.phase a d = .stop) : S.Bigs c d := by
  induction n using Nat.strongRecOn generalizing c with
  | ind n ih =>
    rcases h.cut with ⟨k, so, h⟩ | ⟨k, m, c', so, h, hm, r'⟩
    · rcases h with h | h
      · subst h; cases so; exact .nil _
      · exact absurd hd h
    · exact .cons ⟨a, k, so, h⟩ (ih m hm r')

theorem Run.bigErr {a n c d} (h : S.Run (· = a) n c d) (hd : S.err a d) : ∃ c', S.Bigs c c' ∧ S.BigErr c' := by
  induction n using Nat.strongRecOn generalizing c with
  | ind n ih =>
    rcases h.cut with ⟨k, so, h⟩ | ⟨k, m, c', so, h, hm, r'⟩
    · exact ⟨c, .nil _, a, k, d, so, h, hd⟩
    · obtain ⟨c'', b, e⟩ := ih m hm r'
      exact ⟨c'', .cons ⟨a, k, so, h⟩ b, e⟩

theorem Bigs.append {c d e} (h : S.Bigs c d) (h' : S.Bigs d e) : S.Bigs c e := by
  induction h with
  | nil => exact h'
  | cons b _ ih => exact .cons b (ih h')
end Reduction.Sys

namespace P
variable {P : Prog}

/-- The points inside a segment where a checker offers a crash: before `send`, `announce`, `new`,
`assume`, an assertion that reads the specs, a write to a durable field, the final step of `halt` (after the exit code), and before a step
that sets `i := •`. -/
def CrashPoint (P : Prog) (r : Rec) : Stmt → Prop
  | .send .. => True
  | .announce .. => True
  | .new .. => True
  | .assume _ => True
  | .assumeS _ => True
  | .assertS _ => True
  | .haltNow => True
  | .assign x _ => (P.kind r.kind).durable x = true
  | .choose x _ => (P.kind r.kind).durable x = true
  | .fin => r.i ≠ none
  | .goto _ _ => r.i ≠ none
  | .raise ev _ => r.i ≠ none ∨ ∃ x s, (P.kind r.kind).on r.q ev = some (x, s) ∧ (P.kind r.kind).durable x = true
  | .enterNow q _ => ∃ x s, (P.kind r.kind).entry q = some (x, s) ∧ (P.kind r.kind).own q = false ∧
      (P.kind r.kind).durable x = true
  | _ => False

/-- `→`, where a machine inside a segment crashes only at a crash point -/
def StepCP (P : Prog) (t : Option Addr) (c d : Cfg) : Prop :=
  Step P t c d ∧ ∀ a r r', t = some a → c.M a = some r → d.M a = some r' → r'.st = .crashed →
    ∀ κ m, r.st = .run κ m → ∃ s κ', κ = s :: κ' ∧ CrashPoint P r s

noncomputable def sysCP (P : Prog) : Reduction.Sys Cfg (Option Addr) := ⟨StepCP P, Err P, phase P⟩

/-- what is left of a machine after a crash -/
def crashed (P : Prog) (r : Rec) : Rec :=
  { r with st := .crashed, q := (P.kind r.kind).q0,
           σ := fun x => if (P.kind r.kind).durable x then r.σ x else (P.kind r.kind).σ0 x }

theorem crashed_congr {r r2 : Rec} (hk : r2.kind = r.kind) (hb : r2.b = r.b) (hn : r2.n = r.n) (hi : r2.i = r.i)
    (hr : r2.rcv = r.rcv) (hσ : ∀ x, (P.kind r.kind).durable x = true → r2.σ x = r.σ x) :
    crashed P r2 = crashed P r := by
  unfold crashed
  rw [hk, hb, hn, hi, hr]
  have : (fun x => if (P.kind r.kind).durable x then r2.σ x else (P.kind r.kind).σ0 x) =
      (fun x => if (P.kind r.kind).durable x then r.σ x else (P.kind r.kind).σ0 x) := by
    funext x; split
    · next h => exact hσ x h
    · rfl
  rw [this]

theorem upd_other {σ : Store} {x y v} (h : y ≠ x) : σ.upd x v y = σ y := by
  unfold Store.upd; rw [ite_eq_right h]

/-- Away from the crash points a machine can go on without changing what a crash would leave, or fails. -/
theorem no_point {kd S a r κ d} (hst : r.st = .run κ d) (hn : ∀ s κ', κ = s :: κ' → ¬ CrashPoint P r s) :
    CodeErr P kd S a r ∨ ∃ r2, Act P kd S a r {} r2 ∧ crashed P r2 = crashed P r ∧ r2.st ≠ .crashed ∧
      r2.st ≠ .halted ∧ r2.st.pending = none := by
  have go : ∀ {r2}, Act P kd S a r {} r2 → crashed P r2 = crashed P r → r2.st ≠ .crashed → r2.st ≠ .halted →
      r2.st.pending = none → CodeErr P kd S a r ∨ ∃ r2, Act P kd S a r {} r2 ∧ crashed P r2 = crashed P r ∧
      r2.st ≠ .crashed ∧ r2.st ≠ .halted ∧ r2.st.pending = none := fun h1 h2 h3 h4 h5 => .inr ⟨_, h1, h2, h3, h4, h5⟩
  have same : ∀ {st}, crashed P { r with st := st } = crashed P r := fun {st} =>
    crashed_congr (r2 := { r with st := st }) rfl rfl rfl rfl rfl (fun _ _ => rfl)
  have reset : crashed P { r with σ := r.reset P } = crashed P r := by
    refine crashed_congr (r2 := { r with σ := r.reset P }) rfl rfl rfl rfl rfl (fun x hx => ?_)
    show r.reset P x = r.σ x
    unfold Rec.reset; rw [(P.kind r.kind).durable_field x hx]; rfl
  have set : ∀ {x v st}, ¬ (P.kind r.kind).durable x = true →
      crashed P { r with st := st, σ := r.σ.upd x v } = crashed P r := by
    intro x v st hx
    refine crashed_congr (r2 := { r with st := st, σ := r.σ.upd x v }) rfl rfl rfl rfl rfl (fun y hy => ?_)
    exact upd_other (fun h => hx (h ▸ hy))
  cases κ with
  | nil => exact go (.loc (.endSeg hst)) reset (by simp) (by simp) rfl
  | cons s κ =>
  have hn := hn s κ rfl
  cases s with
  | assign x e =>
    cases h : e.ev a r.σ with
    | none => exact .inl (.assign hst h)
    | some v => exact go (.loc (.assign hst h)) (set hn) (by simp) (by simp) rfl
  | choose x e =>
    cases h : e.ev a r.σ with
    | none => exact .inl (.choose hst (.inl h))
    | some vs =>
      cases vs with
      | nil => exact .inl (.choose hst (.inr h))
      | cons v vs => exact go (.loc (.choose hst h List.mem_cons_self)) (set hn) (by simp) (by simp) rfl
  | assert e =>
    by_cases h : e a r.σ = some true
    · exact go (.loc (.assert hst h)) same (by simp) (by simp) rfl
    · exact .inl (.assert hst h)
  | assertS e => exact absurd trivial hn
  | ite e s1 s2 =>
    cases h : e a r.σ with
    | none => exact .inl (.ite hst h)
    | some b => exact go (.loc (.ite hst h)) same (by simp) (by simp) rfl
  | «while» e s1 =>
    cases h : e a r.σ with
    | none => exact .inl (.while hst h)
    | some b =>
      cases b with
      | true => exact go (.loc (.whileT hst h)) same (by simp) (by simp) rfl
      | false => exact go (.loc (.whileF hst h)) same (by simp) (by simp) rfl
  | goto q e =>
    have hi : r.i = none := Classical.byContradiction hn
    exact go (.loc (.goto hst)) (crashed_congr rfl rfl rfl hi.symm rfl (fun _ _ => rfl)) (by simp) (by simp) rfl
  | raise ev e =>
    simp only [CrashPoint, not_or] at hn
    have hi : r.i = none := Classical.byContradiction hn.1
    cases h : e.ev a r.σ with
    | none => exact .inl (.raiseArg hst h)
    | some v =>
      cases h1 : (P.kind r.kind).on r.q ev with
      | some y =>
        obtain ⟨x, s⟩ := y
        refine go (.loc (.raiseOn hst h h1)) (crashed_congr rfl rfl rfl hi.symm rfl (fun y hy => ?_))
          (by simp) (by simp) rfl
        exact upd_other (fun h => hn.2 ⟨x, s, h1, h ▸ hy⟩)
      | none =>
        cases h2 : (P.kind r.kind).ignore r.q ev with
        | true =>
          exact go (.loc (.raiseIgnore hst h h1 h2)) (crashed_congr rfl rfl rfl hi.symm rfl (fun _ _ => rfl)) (by simp) (by simp) rfl
        | false =>
          by_cases h3 : ev ≠ haltEv ∨ (P.kind r.kind).defer r.q ev = true
          · exact .inl (.raise hst h1 h2 h3)
          · simp only [not_or, Bool.not_eq_true, ne_eq, not_not] at h3
            exact go (.loc (.raiseHalt hst h h1 h2 h3.2 h3.1))
              (crashed_congr rfl rfl rfl hi.symm rfl (fun _ _ => rfl)) (by simp) (by simp) rfl
  | halt => exact go (.loc (.halt hst)) same (by simp) (by simp) rfl
  | receive cs id => exact go (.loc (.receive hst)) same (by simp) (by simp) rfl
  | fin =>
    have hi : r.i = none := Classical.byContradiction hn
    exact go (.loc (.fin hst)) (crashed_congr rfl rfl rfl hi.symm rfl (fun _ _ => rfl)) (by simp) (by simp) rfl
  | enterNow q e =>
    cases h : e.ev a r.σ with
    | none => exact .inl (.enterNow hst h)
    | some v =>
      by_cases h1 : (P.kind r.kind).entry q = none ∨ (P.kind r.kind).own q = true
      case neg =>
        simp only [not_or, Bool.not_eq_true] at h1
        obtain ⟨⟨x, s⟩, h2⟩ := Option.ne_none_iff_exists'.1 h1.1
        refine go (.loc (.enterIn hst h h2 h1.2)) ?_ (by simp) (by simp) rfl
        refine (crashed_congr (r2 := { r with σ := (r.reset P).upd x v }) rfl rfl rfl rfl rfl (fun y hy => ?_))
        have h3 : y ≠ x := fun h => hn ⟨x, s, h2, h1.2, h ▸ hy⟩
        show (r.reset P).upd x v y = r.σ y
        rw [upd_other h3]; unfold Rec.reset; rw [(P.kind r.kind).durable_field y hy]; rfl
      refine go (.loc (.enterNow hst h h1)) ?_ ?_ ?_ ?_
      · exact (crashed_congr (r2 := { r with σ := r.reset P }) rfl rfl rfl rfl rfl (fun _ _ => rfl)).symm.trans reset
      all_goals (dsimp only; split <;> simp [Status.pending])
  | send et ev e => exact absurd trivial hn
  | announce ev e => exact absurd trivial hn
  | new x k e => exact absurd trivial hn
  | assume e => exact absurd trivial hn
  | assumeS e => exact absurd trivial hn
  | haltNow => exact absurd trivial hn

/-- reached by steps of the machine `a` alone, or `a` fails on the way -/
def Alone (P : Prog) (a : Option Addr) (c d : Cfg) : Prop :=
  (∃ n, (sysCP P).Run (· = a) n c d) ∨ ∃ n e, (sysCP P).Run (· = a) n c e ∧ Err P a e

theorem Alone.cons {a} {c c' d : Cfg} (h : StepCP P a c c') (h' : Alone P a c' d) : Alone P a c d := by
  rcases h' with ⟨n, r⟩ | ⟨n, e, r, he⟩
  · exact .inl ⟨n+1, .cons rfl h r⟩
  · exact .inr ⟨n+1, e, .cons rfl h r, he⟩

theorem act_crash {kd S a r e r2} (h : Act P kd S a r e r2) (hs : r2.st = .crashed) :
    r2 = crashed P r ∧ e = { del := r.st.pending, flt := some (.crash r.kind) } ∧
      r.st ≠ .crashed ∧ r.st ≠ .halted := by
  cases h
  case loc h =>
    cases h
    case enterNow => simp only at hs; split at hs <;> cases hs
    all_goals cases hs
  case crash h1 h2 => exact ⟨rfl, rfl, h1, h2⟩
  all_goals cases hs

theorem stop_point {kd a r s κ d} (hst : r.st = .run (s :: κ) d) (h : phaseR P kd a r = .stop) :
    CrashPoint P r s := by
  unfold phaseR at h; simp only [hst] at h
  split at h
  · next h' =>
    rcases h' with ⟨h, _⟩ | ⟨⟨c, rfl⟩, _⟩
    · cases s <;> first | exact trivial | exact h.elim
    · exact trivial
  · cases d <;> cases h

/-- a crash inside a segment can be put off to the next crash point -/
theorem crash_later {a} {c : Cfg}
    (ha : _root_.Acc (fun d' d => Step P (some a) d d' ∧ phase P (some a) d' ≠ .stop) c) :
    ∀ {r κ m}, c.M a = some r → r.st = .run κ m → 0 < c.φ (.crash r.kind) →
    Alone P (some a) c (c.app a (crashed P r) { flt := some (.crash r.kind) }) := by
  induction ha with
  | intro c _ ih =>
    intro r κ m hr hst hf
    -- a crash that is allowed here
    have now : ∀ {c : Cfg} {r}, c.M a = some r → 0 < c.φ (.crash r.kind) → r.st ≠ .crashed → r.st ≠ .halted →
        r.st.pending = none → (∀ κ m, r.st = .run κ m → ∃ s κ', κ = s :: κ' ∧ CrashPoint P r s) →
        Alone P (some a) c (c.app a (crashed P r) { flt := some (.crash r.kind) }) := by
      intro c r hr hf h1 h2 h3 h4
      have h5 : Act P c.kd c.S a r { del := r.st.pending, flt := some (.crash r.kind) } (crashed P r) := .crash h1 h2
      rw [h3] at h5
      refine .inl ⟨1, .cons rfl ⟨.mach hr (.act h5) (fun f h => by cases h; exact hf), ?_⟩ (.nil _)⟩
      intro a' r1 r' e h6 _ _
      cases e; rw [hr] at h6; cases h6; exact h4
    by_cases hp : ∀ s κ', κ = s :: κ' → ¬ CrashPoint P r s
    · rcases no_point (kd := c.kd) (S := c.S) hst hp with h | ⟨r2, h1, h2, h3, h4, h5⟩
      · exact .inr ⟨0, c, .nil _, r, hr, .code h⟩
      · have hs : Step P (some a) c (c.app a r2 {}) := .mach hr (.act h1) (by simp)
        have h2r : (c.app a r2 {}).M a = some r2 := app_self
        have hk : r2.kind = r.kind := act_kind h1
        have hcp : StepCP P (some a) c (c.app a r2 {}) := by
          refine ⟨hs, ?_⟩
          intro a' r1 r' e _ h7 h8
          cases e; rw [h2r] at h7; cases h7; exact absurd h8 h3
        have heq : (c.app a r2 {}).app a (crashed P r2) { flt := some (.crash r2.kind) } =
            c.app a (crashed P r) { flt := some (.crash r.kind) } := by
          rw [h2, hk]
          refine cfg_ext ?_ rfl (by simp [Cfg.app]) rfl
          rw [app_same2]; funext z
          by_cases hz : z = a
          · simp [Cfg.app, hz, pushO]
          · simp [Cfg.app, hz, newAt, pushO]
        have hf2 : 0 < (c.app a r2 {}).φ (.crash r2.kind) := by rw [hk]; exact hf
        rw [← heq]
        refine .cons hcp ?_
        by_cases h6 : ∃ κ m, r2.st = .run κ m
        · obtain ⟨κ2, m2, h6⟩ := h6
          by_cases h7 : phase P (some a) (c.app a r2 {}) = .stop
          · refine now h2r hf2 h3 h4 h5 ?_
            intro κ3 m3 h8
            rw [h6] at h8; cases h8
            rw [phase_some h2r] at h7
            cases κ2 with
            | nil => unfold phaseR at h7; simp only [h6] at h7; cases m2 <;> cases h7
            | cons s κ' => exact ⟨s, κ', rfl, stop_point h6 h7⟩
          · exact ih _ ⟨hs, h7⟩ h2r h6 hf2
        · exact now h2r hf2 h3 h4 h5 (fun κ m h => absurd ⟨κ, m, h⟩ h6)
    · refine now hr hf (by simp [hst]) (by simp [hst]) (by rw [hst]; rfl) ?_
      intro κ' m' h
      rw [hst] at h; cases h
      refine Classical.byContradiction fun h => hp (fun s κ' e h' => h ⟨s, κ', e, h'⟩)

theorem step_alone {a} {c d : Cfg} (h : Step P a c d)
    (ha : _root_.Acc (fun d' d => Step P a d d' ∧ phase P a d' ≠ .stop) c) : Alone P a c d := by
  by_cases hcp : StepCP P a c d
  · exact .inl ⟨1, .cons rfl hcp (.nil _)⟩
  have hcp : ¬ ∀ a' r r', a = some a' → c.M a' = some r → d.M a' = some r' → r'.st = .crashed →
    ∀ κ m, r.st = .run κ m → ∃ s κ', κ = s :: κ' ∧ CrashPoint P r s := fun h' => hcp ⟨h, h'⟩
  simp only [Classical.not_forall, exists_prop] at hcp
  obtain ⟨p, r, r', rfl, hr, hr', hc, κ, m, hst, _⟩ := hcp
  cases h with
  | @mach _ _ r0 e r2 hr0 h hf =>
    rw [hr] at hr0; cases hr0
    rw [app_self] at hr'; cases hr'
    rw [pushO_st] at hc
    cases h with
    | take h _ => rcases go_b h with ⟨_, _, _, _⟩; cases h <;> simp_all
    | idle h _ => cases h <;> simp_all
    | free h => cases h <;> simp_all
    | act h =>
      obtain ⟨rfl, rfl, _, _⟩ := act_crash h hc
      have : r.st.pending = none := by rw [hst]; rfl
      rw [this]
      exact crash_later ha hr hst (hf _ rfl)

theorem Alone.trans {a} {c d e : Cfg} (h : Alone P a c d) (h' : Alone P a d e) : Alone P a c e := by
  rcases h with ⟨n, r⟩ | h
  · induction r with
    | nil => exact h'
    | cons ha s _ ih => cases ha; exact .cons s (ih h')
  · exact .inr h

theorem solo_alone {c0 : Cfg} (hend : SegmentsEnd P c0) {a k} {c d : Cfg} (h : (sys P).Solo a k c d) :
    (sys P).Reach c0 c → Alone P a c d := by
  induction h with
  | nil => intro _; exact .inl ⟨0, .nil _⟩
  | cons s _ _ ih =>
    rintro ⟨n, r⟩
    exact (step_alone s (hend _ _ ⟨n, r⟩)).trans (ih ⟨n+1, r.snoc trivial s⟩)

theorem bigs_cp {c0 : Cfg} (hend : SegmentsEnd P c0) {c d : Cfg} (h : (sys P).Bigs c d) :
    (sys P).Reach c0 c →
    (sysCP P).Bigs c d ∨ ∃ e, (sysCP P).Bigs c e ∧ (sysCP P).BigErr e := by
  induction h with
  | nil => intro _; exact .inl (.nil _)
  | @cons c c1 d b _ ih =>
    rintro ⟨n, r⟩
    obtain ⟨a, k, so, hs⟩ := b
    rcases solo_alone hend so ⟨n, r⟩ with ⟨m, r'⟩ | ⟨m, e, r', he⟩
    · have h1 := r'.bigs hs
      rcases ih (Reducible.run_append r (Reducible.solo_run so)) with h | ⟨e, h, h'⟩
      · exact .inl (h1.append h)
      · exact .inr ⟨e, h1.append h, h'⟩
    · obtain ⟨c', h1, h2⟩ := r'.bigErr he
      exact .inr ⟨c', h1, h2⟩

/-- **Crash points.**  As Theorem 1, for a checker that offers crashes inside a segment only at the
crash points: it fails if and only if some run fails, and if no run fails it reaches every quiet
configuration, up to `Le`. -/
theorem crash_points {c0 : Cfg} (w : WF P c0) (h0 : (sys P).AllStop c0) (hend : SegmentsEnd P c0) :
    ((∃ c a, (sys P).Reach c0 c ∧ Err P a c) ↔ ∃ c, (sysCP P).Bigs c0 c ∧ (sysCP P).BigErr c) ∧
    ((¬ ∃ c a, (sys P).Reach c0 c ∧ Err P a c) →
      ∀ c, (sys P).Reach c0 c → Quiet c → ∃ c', (sysCP P).Bigs c0 c' ∧ Le P c c') := by
  obtain ⟨t1, t2, _⟩ := theorem1 w h0 hend
  have solo_back : ∀ {a k c d}, (sysCP P).Solo a k c d → (sys P).Solo a k c d := by
    intro a k c d h
    induction h with
    | nil => exact .nil _
    | cons s hk _ ih => exact .cons s.1 hk ih
  have back : ∀ {c d}, (sysCP P).Bigs c d → (sys P).Bigs c d := by
    intro c d h
    induction h with
    | nil => exact .nil _
    | cons b _ ih => obtain ⟨a, k, so, hs⟩ := b; exact .cons ⟨a, k, solo_back so, hs⟩ ih
  have e : (∃ c a, (sys P).Reach c0 c ∧ Err P a c) ↔ ∃ c, (sysCP P).Bigs c0 c ∧ (sysCP P).BigErr c := by
    constructor
    · intro h
      obtain ⟨c, b, a, k, d, so, _, he⟩ := t2.1 h
      rcases bigs_cp hend b ⟨0, .nil _⟩ with h | h
      · obtain ⟨n, r⟩ := Reducible.bigs_reach b
        have : ∃ m e, (sysCP P).Run (· = a) m c e ∧ Err P a e := by
          rcases solo_alone hend so ⟨n, r⟩ with ⟨m, r'⟩ | h
          · exact ⟨m, d, r', he⟩
          · exact h
        obtain ⟨m, e, r', he⟩ := this
        obtain ⟨c', h1, h2⟩ := r'.bigErr he
        exact ⟨c', h.append h1, h2⟩
      · exact h
    · rintro ⟨c, b, a, k, d, so, hk, he⟩
      exact t2.2 ⟨c, back b, a, k, d, solo_back so, hk, he⟩
  refine ⟨e, fun hno c hc hq => ?_⟩
  obtain ⟨c', h1, h2⟩ := t1 c hc hq
  rcases bigs_cp hend h1 ⟨0, .nil _⟩ with h | h
  · exact ⟨c', h, h2⟩
  · exact absurd (e.2 h) hno

end P
#print axioms P.crash_points
