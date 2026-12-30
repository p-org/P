/-
Stage 1. An abstract reduction theorem (Lipton), independent of P.

Threads take steps in any order.  Each thread is, in each configuration, in one of four phases:
  stop   it is at a stop point (or idle, or does not exist);
  pre    inside a part that so far has only steps that move right, and that can be left out;
  tent   inside a part that has done its one non-moving step, but can still be left out;
  post   inside a part whose remaining steps all move left; it can no longer be left out.
`le c c'` ("c' is as good as c") is a simulation: equality up to buffer order and the like.
-/
namespace Reduction

inductive Phase | stop | pre | tent | post
deriving DecidableEq

structure Sys (Cfg Thr : Type) where
  step  : Thr → Cfg → Cfg → Prop
  err   : Thr → Cfg → Prop
  phase : Thr → Cfg → Phase

variable {Cfg Thr : Type}

namespace Sys
variable (S : Sys Cfg Thr)

/-- the remaining steps of the part must move left -/
def Late (a : Thr) (c : Cfg) : Prop := S.phase a c = .tent ∨ S.phase a c = .post
/-- the part can still be left out -/
def Undoable (a : Thr) (c : Cfg) : Prop := S.phase a c = .pre ∨ S.phase a c = .tent
def AllStop (c : Cfg) : Prop := ∀ a, S.phase a c = .stop

/-- `n` steps by any threads that satisfy `A` -/
inductive Run (A : Thr → Prop) : Nat → Cfg → Cfg → Prop
  | nil (c) : Run A 0 c c
  | cons {n a c c' d} : A a → S.step a c c' → Run A n c' d → Run A (n+1) c d

/-- `k` steps of the thread `a` alone, not at a stop anywhere strictly in between -/
inductive Solo (a : Thr) : Nat → Cfg → Cfg → Prop
  | nil (c) : Solo a 0 c c
  | cons {k c c' d} : S.step a c c' → (k = 0 ∨ S.phase a c' ≠ .stop) → Solo a k c' d → Solo a (k+1) c d

/-- one step of the reduced relation: one thread runs from stop to stop -/
def Big (c d : Cfg) : Prop := ∃ a k, S.Solo a (k+1) c d ∧ S.phase a d = .stop

inductive Bigs : Cfg → Cfg → Prop
  | nil (c) : Bigs c c
  | cons {c c' d} : S.Big c c' → Bigs c' d → Bigs c d

/-- the reduced relation can make an error next: one thread runs, does not stop, and fails -/
def BigErr (c : Cfg) : Prop := ∃ a k d, S.Solo a k c d ∧ (k = 0 ∨ S.phase a d ≠ .stop) ∧ S.err a d

def Any : Thr → Prop := fun _ => True
def Reach (c d : Cfg) : Prop := ∃ n, S.Run Any n c d
end Sys

/-- The hypotheses.  `Inv` is any invariant of the reachable configurations. -/
structure Reducible (S : Sys Cfg Thr) (Inv : Cfg → Prop) (le : Cfg → Cfg → Prop)
    (undo : Thr → Cfg → Cfg → Prop) : Prop where
  inv_step : ∀ {a c d}, Inv c → S.step a c d → Inv d
  /-- a step of one thread does not change the phase of another -/
  phase_other : ∀ {a b c d}, Inv c → S.step a c d → b ≠ a → S.phase b d = S.phase b c
  /-- a part goes through its phases in order -/
  pre_from : ∀ {a c d}, Inv c → S.step a c d → S.phase a d = .pre → ¬ S.Late a c
  tent_from : ∀ {a c d}, Inv c → S.step a c d → S.phase a d = .tent → S.phase a c ≠ .post
  /-- steps that end in `pre` move right -/
  right : ∀ {a b c d e}, Inv c → S.step a c d → S.phase a d = .pre → b ≠ a → S.step b d e →
    ∃ d' e', S.step b c d' ∧ S.step a d' e' ∧ le e e'
  /-- steps that start in `tent` or `post` move left; the other step may become superfluous -/
  left : ∀ {a b c c1 d}, Inv c → S.Late a c → b ≠ a → S.step b c c1 → S.step a c1 d →
    ∃ c', S.step a c c' ∧ (le d c' ∨ ∃ d', S.step b c' d' ∧ le d d')
  /-- so do errors -/
  err_left : ∀ {a b c c1}, Inv c → S.Late a c → b ≠ a → S.step b c c1 → S.err a c1 → S.err a c
  /-- steps that start in `post` do not remove an error of another thread -/
  err_keep : ∀ {a b c d}, Inv c → S.phase a c = .post → b ≠ a → S.step a c d → S.err b c → S.err b d
  /-- leaving out the part of `a` so far -/
  undo_base : ∀ {a c d}, Inv c → S.step a c d → S.Undoable a d → S.phase a c = .stop → undo a d c
  undo_step : ∀ {a c d e}, Inv c → S.step a c d → S.Undoable a d → S.Undoable a c → undo a c e → undo a d e
  undo_sim : ∀ {a b c d c'}, Inv c → Inv c' → undo a c c' → b ≠ a → S.step b c d →
    ∃ d', S.step b c' d' ∧ undo a d d'
  undo_err : ∀ {a b c c'}, Inv c → Inv c' → undo a c c' → b ≠ a → S.err b c → S.err b c'
  le_refl : ∀ c, le c c
  le_trans : ∀ {c d e}, le c d → le d e → le c e
  le_phase : ∀ {c d} a, le c d → S.phase a d = S.phase a c
  le_sim : ∀ {a c d c'}, le c c' → S.step a c d → ∃ d', S.step a c' d' ∧ le d d'
  le_err : ∀ {a c c'}, le c c' → S.err a c → S.err a c'
  /-- a part that can no longer be left out gets to a stop or fails (blocking only at stops) -/
  ends : ∀ {a c}, Inv c → S.phase a c = .post →
    ∃ k d, S.Solo a k c d ∧ (S.phase a d = .stop ∨ S.err a d)

open Sys
variable {S : Sys Cfg Thr} {Inv : Cfg → Prop} {le : Cfg → Cfg → Prop} {undo : Thr → Cfg → Cfg → Prop}

namespace Reducible
variable (R : Reducible S Inv le undo)
include R

theorem run_inv {A n c d} (h : S.Run A n c d) (hc : Inv c) : Inv d := by
  induction h with
  | nil => exact hc
  | cons _ s _ ih => exact ih (R.inv_step hc s)

theorem solo_inv {a k c d} (h : S.Solo a k c d) (hc : Inv c) : Inv d := by
  induction h with
  | nil => exact hc
  | cons s _ _ ih => exact ih (R.inv_step hc s)

theorem solo_other {a b k c d} (h : S.Solo a k c d) (hc : Inv c) (hb : b ≠ a) :
    S.phase b d = S.phase b c := by
  induction h with
  | nil => rfl
  | cons s _ _ ih => rw [ih (R.inv_step hc s), R.phase_other hc s hb]

theorem run_avoid {a n c d} (h : S.Run (· ≠ a) n c d) (hc : Inv c) : S.phase a d = S.phase a c := by
  induction h with
  | nil => rfl
  | cons hb s _ ih => rw [ih (R.inv_step hc s), R.phase_other hc s (Ne.symm hb)]

theorem run_sim {A n c d} (h : S.Run A n c d) : ∀ {c'}, le c c' → ∃ d', S.Run A n c' d' ∧ le d d' := by
  induction h with
  | nil => intro c' l; exact ⟨c', .nil _, l⟩
  | cons hb s _ ih =>
    intro c' l
    obtain ⟨e, s', l'⟩ := R.le_sim l s
    obtain ⟨d', r, l''⟩ := ih l'
    exact ⟨d', .cons hb s' r, l''⟩

theorem solo_sim {a k c d} (h : S.Solo a k c d) : ∀ {c'}, le c c' → ∃ d', S.Solo a k c' d' ∧ le d d' := by
  induction h with
  | nil => intro c' l; exact ⟨c', .nil _, l⟩
  | cons s hk _ ih =>
    intro c' l
    obtain ⟨e, s', l'⟩ := R.le_sim l s
    obtain ⟨d', r, l''⟩ := ih l'
    exact ⟨d', .cons s' (by rw [R.le_phase _ l']; exact hk) r, l''⟩

/-- a `pre` step of `b` moves right over steps of `a` -/
theorem move_right {a b k c2 c1} (h : S.Solo a k c2 c1) : ∀ {c}, Inv c → a ≠ b → S.step b c c2 →
    S.phase b c2 = .pre → ∃ c1' c1'', S.Solo a k c c1' ∧ S.step b c1' c1'' ∧ le c1 c1'' := by
  induction k generalizing c2 c1 with
  | zero => intro c _ _ s _; cases h; exact ⟨c, c2, .nil _, s, R.le_refl _⟩
  | succ k ih =>
    intro c hc hab s hp
    cases h with
    | cons sa hk rest =>
      rename_i c3
      obtain ⟨d', e', sa', s', l⟩ := R.right hc s hp hab sa
      obtain ⟨c1s, rest', l1⟩ := R.solo_sim rest l
      have hc2 := R.inv_step hc s
      have hd' := R.inv_step hc sa'
      have hpe : S.phase b e' = .pre := by
        rw [R.le_phase b l, R.phase_other hc2 sa (Ne.symm hab), hp]
      have hq : S.phase a d' = S.phase a c3 := by
        rw [← R.phase_other hd' s' hab, R.le_phase a l]
      obtain ⟨c1', c1'', r1, r2, l2⟩ := ih rest' hd' hab s' hpe
      exact ⟨c1', c1'', .cons sa' (by rw [hq]; exact hk) r1, r2, R.le_trans l1 l2⟩

theorem late_step {a c d} (hc : Inv c) (h : S.Late a c) (s : S.step a c d) (hn : S.phase a d ≠ .stop) :
    S.Late a d := by
  cases hp : S.phase a d with
  | stop => exact absurd hp hn
  | pre => exact absurd h (R.pre_from hc s hp)
  | tent => exact .inl hp
  | post => exact .inr hp

/-- steps of `a` in a late phase move left over a step of `b` -/
theorem move_left {a b k c2 c1} (h : S.Solo a k c2 c1) : ∀ {c}, Inv c → b ≠ a → S.step b c c2 →
    S.Late a c → ∃ c1', S.Solo a k c c1' ∧ (le c1 c1' ∨ ∃ c1'', S.step b c1' c1'' ∧ le c1 c1'') := by
  induction k generalizing c2 c1 with
  | zero => intro c _ _ s _; cases h; exact ⟨c, .nil _, .inr ⟨c2, s, R.le_refl _⟩⟩
  | succ k ih =>
    intro c hc hba s hl
    cases h with
    | cons sa hk rest =>
      rename_i c3
      have hc2 := R.inv_step hc s
      have hl2 : S.Late a c2 := by
        unfold Late; rw [R.phase_other hc s (Ne.symm hba)]; exact hl
      obtain ⟨c', sa', h1⟩ := R.left hc hl hba s sa
      have hc' := R.inv_step hc sa'
      cases h1 with
      | inl l =>
        obtain ⟨c1s, rest', l1⟩ := R.solo_sim rest l
        exact ⟨c1s, .cons sa' (by rw [R.le_phase a l]; exact hk) rest', .inl l1⟩
      | inr h2 =>
        obtain ⟨d', s', l⟩ := h2
        have hq : S.phase a c' = S.phase a c3 := by
          rw [← R.phase_other hc' s' (Ne.symm hba), R.le_phase a l]
        obtain ⟨c1s, rest', l1⟩ := R.solo_sim rest l
        cases hk with
        | inl hk0 =>
          subst hk0
          cases rest; cases rest'
          exact ⟨c', .cons sa' (.inl rfl) (.nil _), .inr ⟨_, s', l⟩⟩
        | inr hk1 =>
          have hl3 := R.late_step hc2 hl2 sa hk1
          have hl' : S.Late a c' := by unfold Late; rw [hq]; exact hl3
          obtain ⟨c1', r1, h3⟩ := ih rest' hc' hba s' hl'
          refine ⟨c1', .cons sa' (.inr (by rw [hq]; exact hk1)) r1, ?_⟩
          cases h3 with
          | inl l2 => exact .inl (R.le_trans l1 l2)
          | inr h4 => obtain ⟨c1'', s'', l2⟩ := h4; exact .inr ⟨c1'', s'', R.le_trans l1 l2⟩

/-- what is left of a run after the steps of `a` were moved to its front -/
def Rest (S : Sys Cfg Thr) (le : Cfg → Cfg → Prop) (a : Thr) (m : Nat) (c1 d : Cfg) : Prop :=
  ∃ d', le d d' ∧ ((S.phase a c1 = .stop ∧ S.Run Any m c1 d') ∨ (S.Late a c1 ∧ S.Run (· ≠ a) m c1 d'))

omit R in
theorem _root_.Reduction.Sys.Run.any {A n c d} (h : S.Run A n c d) : S.Run Any n c d := by
  induction h with
  | nil => exact .nil _
  | cons _ s _ ih => exact .cons trivial s ih

theorem rest_le {a m c1 c1' d} (h : Rest S le a m c1 d) (l : le c1 c1') : Rest S le a m c1' d := by
  obtain ⟨d', l1, h⟩ := h
  rcases h with ⟨h, r⟩ | ⟨h, r⟩
  · obtain ⟨d'', r', l2⟩ := R.run_sim r l
    exact ⟨d'', R.le_trans l1 l2, .inl ⟨by rw [R.le_phase a l, h], r'⟩⟩
  · obtain ⟨d'', r', l2⟩ := R.run_sim r l
    exact ⟨d'', R.le_trans l1 l2, .inr ⟨by unfold Late; rw [R.le_phase a l]; exact h, r'⟩⟩

theorem rest_cons {a b m c1 c1' d} (h : Rest S le a m c1' d) (hc : Inv c1) (hb : b ≠ a)
    (s : S.step b c1 c1') : Rest S le a (m+1) c1 d := by
  obtain ⟨d', l1, h⟩ := h
  have hp := R.phase_other hc s (Ne.symm hb)
  rcases h with ⟨h, r⟩ | ⟨h, r⟩
  · exact ⟨d', l1, .inl ⟨by rw [← hp, h], .cons trivial s r⟩⟩
  · exact ⟨d', l1, .inr ⟨by unfold Late; rw [← hp]; exact h, .cons hb s r⟩⟩

theorem extract_late {a n c d} (h : S.Run Any n c d) : Inv c → S.Late a c →
    ∃ k m c1, k + m ≤ n ∧ S.Solo a k c c1 ∧ Rest S le a m c1 d := by
  induction h with
  | nil c => intro _ hl; exact ⟨0, 0, c, Nat.le_refl _, .nil _, c, R.le_refl _, .inr ⟨hl, .nil _⟩⟩
  | @cons n b c c2 d _ s r ih =>
    intro hc hl
    have hc2 := R.inv_step hc s
    by_cases hba : b = a
    · subst hba
      by_cases hs : S.phase b c2 = .stop
      · exact ⟨1, n, c2, by omega, .cons s (.inl rfl) (.nil _), d, R.le_refl _, .inl ⟨hs, r⟩⟩
      · obtain ⟨k, m, c1, hk, so, re⟩ := ih hc2 (R.late_step hc hl s hs)
        exact ⟨k+1, m, c1, by omega, .cons s (.inr hs) so, re⟩
    · have hl2 : S.Late a c2 := by unfold Late; rw [R.phase_other hc s (Ne.symm hba)]; exact hl
      obtain ⟨k, m, c1, hk, so, re⟩ := ih hc2 hl2
      obtain ⟨c1', so', h1⟩ := R.move_left so hc hba s hl
      rcases h1 with l | ⟨c1'', s', l⟩
      · exact ⟨k, m, c1', by omega, so', R.rest_le re l⟩
      · exact ⟨k, m+1, c1', by omega, so', R.rest_cons (R.rest_le re l) (R.solo_inv so' hc) hba s'⟩

/-- a run in which every step ends in phase `pre` -/
inductive _root_.Reduction.Sys.PreRun (S : Sys Cfg Thr) : Nat → Cfg → Cfg → Prop
  | nil (c) : S.PreRun 0 c c
  | cons {n a c c' d} : S.step a c c' → S.phase a c' = .pre → S.PreRun n c' d → S.PreRun (n+1) c d

theorem extract {n c d} (h : S.Run Any n c d) : Inv c → (∀ b, ¬ S.Late b c) →
    S.PreRun n c d ∨ ∃ a k m c1, (k+1) + m ≤ n ∧ S.Solo a (k+1) c c1 ∧ Rest S le a m c1 d := by
  induction h with
  | nil c => intro _ _; exact .inl (.nil _)
  | @cons n b c c2 d _ s r ih =>
    intro hc hn
    have hc2 := R.inv_step hc s
    by_cases hs : S.phase b c2 = .stop
    · exact .inr ⟨b, 0, n, c2, by omega, .cons s (.inl rfl) (.nil _), d, R.le_refl _, .inl ⟨hs, r⟩⟩
    by_cases hl : S.Late b c2
    · obtain ⟨k, m, c1, hk, so, re⟩ := R.extract_late r hc2 hl
      exact .inr ⟨b, k, m, c1, by omega, .cons s (.inr hs) so, re⟩
    have hp : S.phase b c2 = .pre := by
      cases hq : S.phase b c2 with
      | stop => exact absurd hq hs
      | pre => rfl
      | tent => exact absurd (.inl hq) hl
      | post => exact absurd (.inr hq) hl
    have hn2 : ∀ e, ¬ S.Late e c2 := by
      intro e
      by_cases he : e = b
      · subst he; exact hl
      · unfold Late; rw [R.phase_other hc s he]; exact hn e
    rcases ih hc2 hn2 with pr | ⟨a, k, m, c1, hk, so, re⟩
    · exact .inl (.cons s hp pr)
    · by_cases hab : a = b
      · subst hab
        exact .inr ⟨a, k+1, m, c1, by omega, .cons s (.inr hs) so, re⟩
      · obtain ⟨c1', c1'', so', s', l⟩ := R.move_right so hc hab s hp
        exact .inr ⟨a, k, m+1, c1', by omega, so',
          R.rest_cons (R.rest_le re l) (R.solo_inv so' hc) (Ne.symm hab) s'⟩

theorem prerun_pre {b n c d} (h : S.PreRun n c d) : Inv c → S.phase b c = .pre → S.phase b d = .pre := by
  induction h with
  | nil => intro _ h; exact h
  | @cons n a c c' d s hp _ ih =>
    intro hc hb
    refine ih (R.inv_step hc s) ?_
    by_cases h : b = a
    · subst h; exact hp
    · rw [R.phase_other hc s h, hb]

/-- **Reduction, configurations.**  Every reachable configuration in which all threads are at a
stop is reached, up to `le`, by running one thread at a time from stop to stop. -/
theorem reach_stop {n c0 d} (hi : Inv c0) (h0 : S.AllStop c0) (h : S.Run Any n c0 d)
    (hd : S.AllStop d) : ∃ d', S.Bigs c0 d' ∧ le d d' := by
  induction n using Nat.strongRecOn generalizing c0 d with
  | ind n ih =>
    have hnl : ∀ b, ¬ S.Late b c0 := by intro b hb; unfold Late at hb; rw [h0 b] at hb; simp at hb
    rcases R.extract h hi hnl with pr | ⟨a, k, m, c1, hk, so, d', l, re⟩
    · cases pr with
      | nil => exact ⟨c0, .nil _, R.le_refl _⟩
      | cons s hp pr =>
        have := R.prerun_pre pr (R.inv_step hi s) hp
        rw [hd] at this; cases this
    · have hd' : S.AllStop d' := fun b => by rw [R.le_phase b l]; exact hd b
      have hi1 := R.solo_inv so hi
      rcases re with ⟨hs, r⟩ | ⟨hl, r⟩
      · have h1 : S.AllStop c1 := by
          intro b
          by_cases hb : b = a
          · subst hb; exact hs
          · rw [R.solo_other so hi hb]; exact h0 b
        obtain ⟨e, bs, l'⟩ := ih m (by omega) hi1 h1 r hd'
        exact ⟨e, .cons ⟨a, k, so, hs⟩ bs, R.le_trans l l'⟩
      · unfold Late at hl; rw [← R.run_avoid r hi1, hd' a] at hl; simp at hl

omit R in
theorem _root_.Reduction.Sys.Run.snoc {A n c d e a} (h : S.Run A n c d) (ha : A a) (s : S.step a d e) :
    S.Run A (n+1) c e := by
  induction h with
  | nil => exact .cons ha s (.nil _)
  | cons hb s' _ ih => exact .cons hb s' (ih s)

omit R in
theorem _root_.Reduction.Sys.Run.unsnoc {A n c e} (h : S.Run A (n+1) c e) :
    ∃ d a, S.Run A n c d ∧ A a ∧ S.step a d e := by
  induction n generalizing c with
  | zero => cases h with | cons ha s r => cases r; exact ⟨c, _, .nil _, ha, s⟩
  | succ n ih =>
    cases h with
    | cons ha s r => obtain ⟨d, a, r', ha', s'⟩ := ih r; exact ⟨d, a, .cons ha s r', ha', s'⟩

/-- the unfinished part of `b` can be left out of a run -/
theorem delete {b n c d} (hi : Inv c) (hb : S.phase b c = .stop) (h : S.Run Any n c d)
    (hu : S.Undoable b d) : ∃ m d', m < n ∧ S.Run Any m c d' ∧ undo b d d' := by
  induction n generalizing d with
  | zero => cases h; unfold Undoable at hu; rw [hb] at hu; simp at hu
  | succ n ih =>
    obtain ⟨c', e, r, _, s⟩ := h.unsnoc
    have hc' := R.run_inv r hi
    by_cases he : e = b
    · subst he
      by_cases hs : S.phase e c' = .stop
      · exact ⟨n, c', by omega, r, R.undo_base hc' s hu hs⟩
      · have hu' : S.Undoable e c' := by
          cases hq : S.phase e c' with
          | stop => exact absurd hq hs
          | pre => exact .inl hq
          | tent => exact .inr hq
          | post =>
            rcases hu with h | h
            · exact absurd (.inr hq) (R.pre_from hc' s h)
            · exact absurd hq (R.tent_from hc' s h)
        obtain ⟨m, d', hm, r', u⟩ := ih r hu'
        exact ⟨m, d', by omega, r', R.undo_step hc' s hu hu' u⟩
    · have hu' : S.Undoable b c' := by
        unfold Undoable; rw [← R.phase_other hc' s (Ne.symm he)]; exact hu
      obtain ⟨m, d', hm, r', u⟩ := ih r hu'
      obtain ⟨d'', s', u'⟩ := R.undo_sim hc' (R.run_inv r' hi) u he s
      exact ⟨m+1, d'', by omega, r'.snoc trivial s', u'⟩

omit R in
theorem _root_.Reduction.Sys.Solo.append {a k j c d e} (h : S.Solo a k c d) (h' : S.Solo a j d e)
    (hn : S.phase a d ≠ .stop) : S.Solo a (k+j) c e := by
  induction h with
  | nil => simpa using h'
  | @cons k c c' d s hk r ih =>
    have := ih h' hn
    rw [Nat.add_right_comm]
    refine .cons s (.inr ?_) this
    rcases hk with hk | hk
    · subst hk; cases r; exact hn
    · exact hk

/-- `Late` steps move left over a whole run of other threads -/
theorem move_left_run {a j m c d e} (r : S.Run (· ≠ a) m c d) : Inv c → S.Late a c → S.Solo a j d e →
    ∃ c' m' e', m' ≤ m ∧ S.Solo a j c c' ∧ S.Run (· ≠ a) m' c' e' ∧ le e e' := by
  induction r generalizing e with
  | nil c => intro _ _ so; exact ⟨e, 0, e, Nat.le_refl _, so, .nil _, R.le_refl _⟩
  | @cons m b c c2 d hb s _ ih =>
    intro hc hl so
    have hl2 : S.Late a c2 := by unfold Late; rw [R.phase_other hc s (Ne.symm hb)]; exact hl
    obtain ⟨c1, m', e', hm, so1, r1, l1⟩ := ih (R.inv_step hc s) hl2 so
    obtain ⟨c1', so', h1⟩ := R.move_left so1 hc hb s hl
    rcases h1 with l | ⟨c1'', s', l⟩
    · obtain ⟨e'', r2, l2⟩ := R.run_sim r1 l
      exact ⟨c1', m', e'', by omega, so', r2, R.le_trans l1 l2⟩
    · obtain ⟨e'', r2, l2⟩ := R.run_sim r1 l
      exact ⟨c1', m'+1, e'', by omega, so', .cons hb s' r2, R.le_trans l1 l2⟩

theorem err_left_run {a m c d} (r : S.Run (· ≠ a) m c d) : Inv c → S.Late a c → S.err a d → S.err a c := by
  induction r with
  | nil => intro _ _ h; exact h
  | @cons m b c c2 d hb s _ ih =>
    intro hc hl he
    have hl2 : S.Late a c2 := by unfold Late; rw [R.phase_other hc s (Ne.symm hb)]; exact hl
    exact R.err_left hc hl hb s (ih (R.inv_step hc s) hl2 he)

/-- an error of `b` survives when another thread finishes its part -/
theorem err_keep_solo {a b k c d} (h : S.Solo a k c d) : Inv c → S.phase a c = .post → b ≠ a →
    S.err b c → S.err b d := by
  induction h with
  | nil => intro _ _ _ h; exact h
  | @cons k c c' d s hk r ih =>
    intro hc hp hb he
    have he' := R.err_keep hc hp hb s he
    rcases hk with hk | hk
    · subst hk; cases r; exact he'
    · refine ih (R.inv_step hc s) ?_ hb he'
      cases hq : S.phase a c' with
      | stop => exact absurd hq hk
      | pre => exact absurd (.inr hp) (R.pre_from hc s hq)
      | tent => exact absurd hp (R.tent_from hc s hq)
      | post => rfl

theorem prerun_solo {a n c d} (h : S.PreRun n c d) : Inv c → (∀ b, b ≠ a → ¬ S.Undoable b d) →
    S.Solo a n c d ∧ (n = 0 ∨ S.phase a d = .pre) := by
  induction h with
  | nil => intro _ _; exact ⟨.nil _, .inl rfl⟩
  | @cons n b c c' d s hp r ih =>
    intro hc hu
    have hpd := R.prerun_pre r (R.inv_step hc s) hp
    by_cases hb : b = a
    · subst hb
      exact ⟨.cons s (.inr (by rw [hp]; simp)) (ih (R.inv_step hc s) hu).1, .inr hpd⟩
    · exact absurd (.inl hpd) (hu b hb)

omit R in
theorem late_ne {a c} (h : S.Late a c) : S.phase a c ≠ .stop := by
  intro h'; unfold Late at h; rw [h'] at h; simp at h

/-- **Reduction, errors.**  If some run fails, then running one thread at a time from stop to stop
also fails (perhaps with a different error). -/
theorem reach_err {n a c0 d} (hi : Inv c0) (h0 : S.AllStop c0) (h : S.Run Any n c0 d)
    (he : S.err a d) : ∃ d', S.Bigs c0 d' ∧ S.BigErr d' := by
  induction n using Nat.strongRecOn generalizing a c0 d with
  | ind n ih =>
    by_cases hu : ∃ b, b ≠ a ∧ S.Undoable b d
    · obtain ⟨b, hb, hu⟩ := hu
      obtain ⟨m, d', hm, r, u⟩ := R.delete hi (h0 b) h hu
      exact ih m hm hi h0 r (R.undo_err (R.run_inv h hi) (R.run_inv r hi) u (Ne.symm hb) he)
    have hu' : ∀ b, b ≠ a → ¬ S.Undoable b d := fun b hb h => hu ⟨b, hb, h⟩
    have hnl : ∀ b, ¬ S.Late b c0 := by intro b hb; exact late_ne hb (h0 b)
    rcases R.extract h hi hnl with pr | ⟨b, k, m, c1, hk, so, d', l, re⟩
    · obtain ⟨so, hp⟩ := R.prerun_solo pr hi hu'
      refine ⟨c0, .nil _, a, n, d, so, ?_, he⟩
      rcases hp with hp | hp
      · exact .inl hp
      · exact .inr (by rw [hp]; simp)
    have he' := R.le_err l he
    have hi1 := R.solo_inv so hi
    have big : ∀ {k c1 m e d}, S.Solo b (k+1) c0 c1 → S.phase b c1 = .stop → S.Run Any m c1 d → m < n →
        S.err e d → ∃ d', S.Bigs c0 d' ∧ S.BigErr d' := by
      intro k c1 m e d so hs r hm he
      have h1 : S.AllStop c1 := by
        intro x
        by_cases hx : x = b
        · subst hx; exact hs
        · rw [R.solo_other so hi hx]; exact h0 x
      obtain ⟨e, bs, be⟩ := ih m hm (R.solo_inv so hi) h1 r he
      exact ⟨e, .cons ⟨b, k, so, hs⟩ bs, be⟩
    rcases re with ⟨hs, r⟩ | ⟨hl, r⟩
    · exact big so hs r (by omega) he'
    by_cases hba : b = a
    · subst hba
      exact ⟨c0, .nil _, b, k+1, c1, so, .inr (late_ne hl), R.err_left_run r hi1 hl he'⟩
    -- `b` is past the point of no return: let it finish, and move that to the front
    have hpd : S.phase b d' = .post := by
      have h1 : S.phase b d' = S.phase b c1 := R.run_avoid r hi1
      have h2 := hu' b hba
      unfold Undoable at h2; rw [← R.le_phase b l, h1] at h2
      rcases hl with hl | hl
      · exact absurd (.inr hl) h2
      · rw [h1, hl]
    obtain ⟨j, e, so2, hend⟩ := R.ends (R.run_inv r hi1) hpd
    obtain ⟨c1', m', e', hm', so1, r1, l1⟩ := R.move_left_run r hi1 hl so2
    have so' := so.append so1 (late_ne hl)
    have hc1' := R.solo_inv so1 hi1
    by_cases hs : S.phase b e = .stop
    · have hs' : S.phase b c1' = .stop := by rw [← R.run_avoid r1 hc1', R.le_phase b l1, hs]
      rw [Nat.add_right_comm] at so'
      exact big so' hs' r1.any (by omega)
        (R.le_err l1 (R.err_keep_solo so2 (R.run_inv r hi1) hpd (Ne.symm hba) he'))
    · have hee : S.err b e' := R.le_err l1 (hend.resolve_left hs)
      have hs' : S.phase b c1' ≠ .stop := by rw [← R.run_avoid r1 hc1', R.le_phase b l1]; exact hs
      have hl' : S.Late b c1' := by
        have : ∀ {j c d}, S.Solo b j c d → Inv c → S.Late b c → S.phase b d ≠ .stop → S.Late b d := by
          intro j c d h
          induction h with
          | nil => intro _ h _; exact h
          | cons s hk r ih =>
            intro hc hl hd
            refine ih (R.inv_step hc s) (R.late_step hc hl s ?_) hd
            rcases hk with hk | hk
            · subst hk; cases r; exact hd
            · exact hk
        exact this so1 hi1 hl hs'
      exact ⟨c0, .nil _, b, _, c1', so', .inr hs', R.err_left_run r1 hc1' hl' hee⟩

omit R in
theorem solo_run {a k c d} (h : S.Solo a k c d) : S.Run Any k c d := by
  induction h with
  | nil => exact .nil _
  | cons s _ _ ih => exact .cons trivial s ih

omit R in
theorem run_append {n m c d e} (h : S.Run Any n c d) (h' : S.Run Any m d e) : S.Reach c e := by
  induction h with
  | nil => exact ⟨m, h'⟩
  | cons hb s _ ih => obtain ⟨k, r⟩ := ih h'; exact ⟨k+1, .cons hb s r⟩

omit R in
/-- the reduced relation is part of the full one -/
theorem bigs_reach {c d} (h : S.Bigs c d) : S.Reach c d := by
  induction h with
  | nil => exact ⟨0, .nil _⟩
  | cons b _ ih =>
    obtain ⟨a, k, so, _⟩ := b
    obtain ⟨n, r⟩ := ih
    exact run_append (solo_run so) r

/-- **Reduction.** -/
theorem reduction {c0} (hi : Inv c0) (h0 : S.AllStop c0) :
    (∀ d, S.Reach c0 d → S.AllStop d → ∃ d', S.Bigs c0 d' ∧ le d d') ∧
    ((∃ d a, S.Reach c0 d ∧ S.err a d) ↔ ∃ d, S.Bigs c0 d ∧ S.BigErr d) := by
  refine ⟨fun d ⟨_, h⟩ hd => R.reach_stop hi h0 h hd, ?_, ?_⟩
  · rintro ⟨d, a, ⟨_, h⟩, he⟩; exact R.reach_err hi h0 h he
  · rintro ⟨d, bs, a, k, e, so, _, he⟩
    obtain ⟨n, r⟩ := bigs_reach bs
    exact ⟨e, a, run_append r (solo_run so), he⟩

end Reducible
end Reduction
