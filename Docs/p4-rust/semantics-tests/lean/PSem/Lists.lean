/- Facts about buffers: taking, appending, losing and duplicating messages. -/
import PSem.Defs
open Classical
namespace P

theorem split_mem {α} {l r l' r' : List α} {x : α} (h : l ++ r = l' ++ x :: r') :
    (∃ u, l = l' ++ x :: u ∧ r' = u ++ r) ∨ (∃ u, l' = l ++ u ∧ r = u ++ x :: r') := by
  rw [List.append_eq_append_iff] at h
  rcases h with ⟨u, h1, h2⟩ | ⟨u, h1, h2⟩
  · exact .inr ⟨u, h1, h2⟩
  · cases u with
    | nil => exact .inr ⟨[], by simp at h1; simp [h1], by simpa using h2.symm⟩
    | cons y u =>
      simp at h2
      exact .inl ⟨u, by rw [h1, h2.1], h2.2⟩

theorem BufEq.refl (β : Buf) (b : List Msg) : BufEq β b b := by
  cases β
  · exact List.Perm.refl _
  · intro a; rfl
  · rfl

theorem BufEq.trans {β : Buf} {b c d : List Msg} (h : BufEq β b c) (h' : BufEq β c d) : BufEq β b d := by
  cases β
  · exact List.Perm.trans h h'
  · intro a; exact (h a).trans (h' a)
  · exact Eq.trans h h'

theorem BufEq.append {β : Buf} {b c : List Msg} (h : BufEq β b c) (x : List Msg) :
    BufEq β (b ++ x) (c ++ x) := by
  cases β
  · exact List.Perm.append_right x h
  · intro a; simp only [List.filter_append, h a]
  · exact congrArg (· ++ x) h

theorem BufEq.swap {β : Buf} {b : List Msg} {x y : Msg} (hs : x.src ≠ y.src) (hq : β ≠ .queue) :
    BufEq β (b ++ [x] ++ [y]) (b ++ [y] ++ [x]) := by
  cases β
  · simp only [List.append_assoc, List.singleton_append]
    exact List.Perm.append_left b (List.Perm.swap y x [])
  · intro a
    simp only [List.filter_append, List.append_assoc]
    congr 1
    by_cases h : x.src = a
    · have : y.src ≠ a := fun h' => hs (h.trans h'.symm)
      simp [this]
    · simp [h]
  · exact absurd rfl hq

/-- a message of `b` is in every equivalent `c`, at the place that its sender's order demands -/
theorem perSender_split {l r c : List Msg} {m : Msg} (h : BufEq .perSender (l ++ m :: r) c) :
    ∃ l' r', c = l' ++ m :: r' ∧ l.filter (·.src = m.src) = l'.filter (·.src = m.src) ∧
      r.filter (·.src = m.src) = r'.filter (·.src = m.src) ∧
      (∀ a, a ≠ m.src → (l ++ r).filter (·.src = a) = (l' ++ r').filter (·.src = a)) := by
  have h0 := h m.src
  simp only [List.filter_append, List.filter_cons, decide_true, ite_true] at h0
  obtain ⟨c1, c2, hc, h1, h2⟩ := List.filter_eq_append_iff.1 h0.symm
  obtain ⟨d1, d2, hd, h3, _, h4⟩ := List.filter_eq_cons_iff.1 h2
  have h3' : d1.filter (·.src = m.src) = [] := by
    rw [List.filter_eq_nil_iff]; exact h3
  refine ⟨c1 ++ d1, d2, by rw [hc, hd]; simp, by simp [h1, h3'], h4.symm, ?_⟩
  intro a ha
  have := h a
  rw [hc, hd] at this
  simpa [List.filter_append, List.filter_cons, Ne.symm ha] using this

theorem CanTake.append {β : Buf} {acc : Msg → Prop} {b b' : List Msg} {m : Msg}
    (h : CanTake β acc b m b') (x : List Msg) : CanTake β acc (b ++ x) m (b' ++ x) := by
  obtain ⟨l, r, h1, h2, h3, h4⟩ := h
  exact ⟨l, r ++ x, by simp [h1], by simp [h2], h3, h4⟩

theorem CanTake.sublist {β : Buf} {acc : Msg → Prop} {b b' : List Msg} {m : Msg}
    (h : CanTake β acc b m b') : List.Sublist b' b := by
  obtain ⟨l, r, h1, h2, h3, h4⟩ := h
  rw [h1, h2]
  exact List.Sublist.append (List.Sublist.refl l) (List.sublist_cons_self m r)

theorem CanTake.mem {β : Buf} {acc : Msg → Prop} {b b' : List Msg} {m : Msg}
    (h : CanTake β acc b m b') : m ∈ b ∧ acc m := by
  obtain ⟨l, r, h1, h2, h3, h4⟩ := h
  exact ⟨by simp [h1], h3⟩

theorem CanTake.sim {β : Buf} {acc : Msg → Prop} {b b' c : List Msg} {m : Msg}
    (h : CanTake β acc b m b') (e : BufEq β b c) : ∃ c', CanTake β acc c m c' ∧ BufEq β b' c' := by
  obtain ⟨l, r, h1, h2, h3, h4⟩ := h
  subst h1; subst h2
  cases β
  · have hm : m ∈ c := (List.Perm.mem_iff e).1 (by simp)
    obtain ⟨l', r', hc⟩ := List.append_of_mem hm
    subst hc
    refine ⟨l' ++ r', ⟨l', r', rfl, rfl, h3, trivial⟩, ?_⟩
    have e1 : (m :: (l ++ r)).Perm (m :: (l' ++ r')) :=
      (List.perm_middle.symm.trans e).trans List.perm_middle
    exact (List.perm_cons m).1 e1
  · obtain ⟨l', r', hc, e1, e2, e3⟩ := perSender_split e
    refine ⟨l' ++ r', ⟨l', r', hc, rfl, h3, ?_⟩, ?_⟩
    · intro x hx hs
      have : x ∈ l'.filter (·.src = m.src) := by simp [hx, hs]
      rw [← e1] at this
      exact h4 x ((List.mem_filter.1 this).1) hs
    · intro a
      by_cases ha : a = m.src
      · subst ha; simp only [List.filter_append, e1, e2]
      · exact e3 a ha
  · cases e; exact ⟨l ++ r, ⟨l, r, rfl, rfl, h3, h4⟩, rfl⟩

theorem BufEq.mem {β : Buf} {b c : List Msg} (e : BufEq β b c) {m : Msg} : m ∈ b ↔ m ∈ c := by
  cases β
  · exact List.Perm.mem_iff e
  · have := e m.src
    constructor <;> intro h
    · have h' : m ∈ b.filter (·.src = m.src) := by simp [h]
      rw [this] at h'; exact (List.mem_filter.1 h').1
    · have h' : m ∈ c.filter (·.src = m.src) := by simp [h]
      rw [← this] at h'; exact (List.mem_filter.1 h').1
  · cases e; rfl

theorem NetB.append {f : Fault} {b b' : List Msg} (h : NetB f b b') (x : List Msg) :
    NetB f (b ++ x) (b' ++ x) := by
  cases h with
  | @lose l m r =>
    have := @NetB.lose l m (r ++ x); simpa using this
  | @dup l m r1 r2 =>
    have := @NetB.dup l m r1 (r2 ++ x); simpa using this

theorem NetB.sim {β : Buf} {f : Fault} {b b' c : List Msg} (h : NetB f b b') (e : BufEq β b c) :
    ∃ c', NetB f c c' ∧ BufEq β b' c' := by
  cases h with
  | @lose l m r =>
    cases β
    · obtain ⟨c', ⟨l', r', h1, h2, _⟩, h'⟩ :=
        CanTake.sim (β := .bag) (acc := fun _ => True) ⟨l, r, rfl, rfl, trivial, trivial⟩ e
      subst h1; subst h2; exact ⟨_, .lose, h'⟩
    · obtain ⟨l', r', hc, e1, e2, e3⟩ := perSender_split e
      subst hc
      refine ⟨_, .lose, ?_⟩
      intro a
      by_cases ha : a = m.src
      · subst ha; simp only [List.filter_append, e1, e2]
      · exact e3 a ha
    · cases e; exact ⟨_, .lose, rfl⟩
  | @dup l m r1 r2 =>
    cases β
    · have hm : m ∈ c := (List.Perm.mem_iff e).1 (by simp)
      obtain ⟨l', r', hc⟩ := List.append_of_mem hm
      subst hc
      refine ⟨_, @NetB.dup l' m [] r', ?_⟩
      have e1 : (l ++ m :: (r1 ++ m :: r2)).Perm (m :: (l ++ m :: (r1 ++ r2))) :=
        List.perm_middle.trans ((List.perm_middle.append_left l).cons m)
      have e2 : (l' ++ m :: ([] ++ m :: r')).Perm (m :: (l' ++ m :: ([] ++ r'))) := List.perm_middle
      exact (e1.trans (List.Perm.cons m e)).trans e2.symm
    · obtain ⟨l', r', hc, e1, e2, e3⟩ := perSender_split e
      subst hc
      rw [List.filter_append] at e2
      obtain ⟨u, v, hr, h1, h2⟩ := List.filter_eq_append_iff.1 e2.symm
      subst hr
      refine ⟨_, @NetB.dup l' m u v, ?_⟩
      intro a
      by_cases ha : a = m.src
      · subst ha; simp only [List.filter_append, List.filter_cons, e1, h1, h2]
      · have := e3 a ha
        simp only [List.filter_append, List.filter_cons, Ne.symm ha, decide_false] at this ⊢
        simpa using this
    · cases e; exact ⟨_, .dup, rfl⟩

/-- a fault on the buffer that is left after taking `m` can happen before taking it -/
theorem CanTake.net {β : Buf} {acc : Msg → Prop} {f : Fault} {b b1 b2 : List Msg} {m : Msg}
    (h : CanTake β acc b m b1) (h' : NetB f b1 b2) : ∃ b1', NetB f b b1' ∧ CanTake β acc b1' m b2 := by
  obtain ⟨l, r, h1, h2, h3, h4⟩ := h
  subst h1
  generalize hb : b1 = b1' at h'
  cases h' with
  | @lose l' x r' =>
    rw [h2] at hb
    rcases split_mem hb with ⟨u, e1, e2⟩ | ⟨u, e1, e2⟩
    · subst e1; subst e2
      refine ⟨l' ++ (u ++ m :: r), ?_, l' ++ u, r, by simp, by simp, h3, ?_⟩
      · have := @NetB.lose l' x (u ++ m :: r); simpa using this
      · cases β
        · trivial
        · intro y hy; exact h4 y (by simp at hy ⊢; rcases hy with h | h <;> simp [h])
        · intro y hy; exact h4 y (by simp at hy ⊢; rcases hy with h | h <;> simp [h])
    · subst e1; subst e2
      refine ⟨(l ++ m :: u) ++ r', ?_, l, u ++ r', by simp, by simp, h3, h4⟩
      have := @NetB.lose (l ++ m :: u) x r'; simpa using this
  | @dup l' x r1 r2 =>
    rw [h2] at hb
    rcases split_mem hb with ⟨u, e1, e2⟩ | ⟨u, e1, e2⟩
    · subst e1
      rw [List.append_eq_append_iff] at e2
      rcases e2 with ⟨v, e3, e4⟩ | ⟨v, e3, e4⟩
      · -- the copy goes before `m`
        subst e3; subst e4
        refine ⟨l' ++ x :: (r1 ++ x :: (v ++ m :: r)), ?_, l' ++ x :: (r1 ++ x :: v), r,
          by simp, by simp, h3, ?_⟩
        · have := @NetB.dup l' x r1 (v ++ m :: r); simpa using this
        · cases β
          · trivial
          · intro y hy
            refine h4 y ?_
            simp at hy ⊢
            rcases hy with h | h | h | h | h <;> simp [h]
          · intro y hy
            refine h4 y ?_
            simp at hy ⊢
            rcases hy with h | h | h | h | h <;> simp [h]
      · subst e3; subst e4
        refine ⟨l' ++ x :: ((u ++ m :: v) ++ x :: r2), ?_, l' ++ x :: u, v ++ x :: r2,
          by simp, by simp, h3, h4⟩
        have := @NetB.dup l' x (u ++ m :: v) r2; simpa using this
    · subst e1; subst e2
      refine ⟨(l ++ m :: u) ++ x :: (r1 ++ x :: r2), ?_, l, u ++ x :: (r1 ++ x :: r2),
        by simp, by simp, h3, h4⟩
      have := @NetB.dup (l ++ m :: u) x r1 r2; simpa using this

theorem NetB.sublist {f : Fault} {b b1 c : List Msg} (h : NetB f b b1) (s : List.Sublist b c) :
    ∃ c1, NetB f c c1 ∧ List.Sublist b1 c1 := by
  cases h with
  | @lose l m r =>
    obtain ⟨c1, c2, hc, s1, s2⟩ := List.append_sublist_iff.1 s
    obtain ⟨d1, d2, hd, hm, s3⟩ := List.cons_sublist_iff.1 s2
    obtain ⟨e1, e2, he⟩ := List.append_of_mem hm
    subst hc; subst hd; subst he
    refine ⟨(c1 ++ e1) ++ (e2 ++ d2), ?_, ?_⟩
    · have := @NetB.lose (c1 ++ e1) m (e2 ++ d2); simpa using this
    · exact (s1.trans (List.sublist_append_left _ _)).append (s3.trans (List.sublist_append_right _ _))
  | @dup l m r1 r2 =>
    obtain ⟨c1, c2, hc, s1, s2⟩ := List.append_sublist_iff.1 s
    obtain ⟨d1, d2, hd, hm, s3⟩ := List.cons_sublist_iff.1 s2
    obtain ⟨e1, e2, he⟩ := List.append_of_mem hm
    obtain ⟨g1, g2, hg, s4, s5⟩ := List.append_sublist_iff.1 s3
    subst hc; subst hd; subst he; subst hg
    refine ⟨(c1 ++ e1) ++ m :: ((e2 ++ g1) ++ m :: g2), ?_, ?_⟩
    · have := @NetB.dup (c1 ++ e1) m (e2 ++ g1) g2; simpa using this
    · exact (s1.trans (List.sublist_append_left _ _)).append
        (((s4.trans (List.sublist_append_right _ _)).append (s5.cons_cons m)).cons_cons m)

end P
