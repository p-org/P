/- Theorem 3: a more liberal buffer kind allows every run of a stricter one. -/
import PSem.CrashPoints
open Classical Reduction
namespace P

/-- `queue ≤ perSender ≤ bag` -/
def Buf.le : Buf → Buf → Prop
  | .queue, _ => True
  | .perSender, .queue => False
  | .perSender, _ => True
  | .bag, .bag => True
  | .bag, _ => False

/-- the same program with other buffer kinds -/
def Prog.withBuf (P : Prog) (β : Kind → Buf) : Prog :=
  { P with kind := fun k => { P.kind k with buf := β k } }

abbrev Msg.from? (s : Addr) (b : List Msg) : List Msg := b.filter (·.src = s)

/-- `b2` is `b1` with the messages `p s` (at most one per sender `s`) added early -/
def BufSim (β : Buf) (p : Addr → List Msg) (b1 b2 : List Msg) : Prop :=
  match β with
  | .bag => ∀ s, (Msg.from? s b2).Perm (Msg.from? s b1 ++ p s)
  | .perSender => ∀ s, Msg.from? s b2 = Msg.from? s b1 ++ p s
  | .queue => b2 = b1 ∧ ∀ s, p s = []

theorem BufSim.refl {β p b} (h : ∀ s, p s = []) : BufSim β p b b := by
  cases β
  · intro s; rw [h]; simp
  · intro s; rw [h]; simp
  · exact ⟨rfl, h⟩

theorem BufSim.push {β p b1 b2} {m : Msg} (h : BufSim β p b1 b2) (hm : p m.src = []) :
    BufSim β p (b1 ++ [m]) (b2 ++ [m]) := by
  cases β
  · intro s
    have := h s
    by_cases hs : m.src = s
    · subst hs
      rw [hm] at this ⊢
      simp only [Msg.from?, List.filter_append, List.append_nil] at this ⊢
      exact this.append_right _
    · simp only [Msg.from?, List.filter_append] at this ⊢
      simpa [hs] using this
  · intro s
    have := h s
    by_cases hs : m.src = s
    · subst hs
      rw [hm] at this ⊢
      simp only [Msg.from?, List.filter_append, List.append_nil] at this ⊢
      rw [this]
    · simp only [Msg.from?, List.filter_append] at this ⊢
      simpa [hs] using this
  · exact ⟨by rw [h.1], h.2⟩

/-- the second program delivers `m`, the first one not yet -/
theorem BufSim.early {β p p' b1 b2} {m : Msg} (h : BufSim β p b1 b2) (hm : p m.src = []) (hβ : β ≠ .queue)
    (h1 : p' m.src = [m]) (h2 : ∀ s, s ≠ m.src → p' s = p s) : BufSim β p' b1 (b2 ++ [m]) := by
  cases β
  · intro s
    have := h s
    by_cases hs : m.src = s
    · subst hs
      rw [hm] at this; rw [h1]
      simp only [Msg.from?, List.filter_append, List.append_nil] at this ⊢
      simpa using this.append_right [m]
    · rw [h2 s (Ne.symm hs)]
      simp only [Msg.from?, List.filter_append] at this ⊢
      simpa [hs] using this
  · intro s
    have := h s
    by_cases hs : m.src = s
    · subst hs
      rw [hm] at this; rw [h1]
      simp only [Msg.from?, List.filter_append, List.append_nil] at this ⊢
      rw [this]; simp
    · rw [h2 s (Ne.symm hs)]
      simp only [Msg.from?, List.filter_append] at this ⊢
      simpa [hs] using this
  · exact absurd rfl hβ

/-- now the first program delivers it too -/
theorem BufSim.late {β p p' b1 b2} {m : Msg} (h : BufSim β p b1 b2) (hm : p m.src = [m])
    (h1 : p' m.src = []) (h2 : ∀ s, s ≠ m.src → p' s = p s) : BufSim β p' (b1 ++ [m]) b2 := by
  cases β
  · intro s
    have := h s
    by_cases hs : m.src = s
    · subst hs
      rw [hm] at this; rw [h1]
      simp only [Msg.from?, List.filter_append] at this ⊢
      simpa using this
    · rw [h2 s (Ne.symm hs)]
      simp only [Msg.from?, List.filter_append] at this ⊢
      simpa [hs] using this
  · intro s
    have := h s
    by_cases hs : m.src = s
    · subst hs
      rw [hm] at this; rw [h1]
      simp only [Msg.from?, List.filter_append] at this ⊢
      simpa using this
    · rw [h2 s (Ne.symm hs)]
      simp only [Msg.from?, List.filter_append] at this ⊢
      simpa [hs] using this
  · rw [h.2] at hm; cases hm

theorem BufSim.congr {β p p' b1 b2} (h : BufSim β p b1 b2) (hp : ∀ s, p' s = p s) : BufSim β p' b1 b2 := by
  have : p' = p := funext hp
  rw [this]; exact h

/-- one message `m` of `b1` stands in `b2`, with the same messages of its sender before and after -/
theorem BufSim.split {β p l r b2} {m : Msg} (h : BufSim β p (l ++ m :: r) b2) (hβ : β ≠ .queue) :
    ∃ l' r', b2 = l' ++ m :: r' ∧
      (β = .perSender → Msg.from? m.src l' = Msg.from? m.src l ∧
        Msg.from? m.src r' = Msg.from? m.src r ++ p m.src) ∧
      BufSim β p (l ++ r) (l' ++ r') := by
  cases β
  · have h0 := h m.src
    have hm : m ∈ b2 := by
      have : m ∈ Msg.from? m.src b2 := h0.mem_iff.2 (by simp [Msg.from?])
      exact (List.mem_filter.1 this).1
    obtain ⟨l', r', hb⟩ := List.append_of_mem hm
    subst hb
    refine ⟨l', r', rfl, by simp, fun s => ?_⟩
    have := h s
    by_cases hs : m.src = s
    · subst hs
      simp only [Msg.from?, List.filter_append, List.filter_cons, decide_true, ite_true, List.append_assoc,
        List.cons_append] at this ⊢
      exact (List.perm_cons m).1 ((List.perm_middle.symm.trans this).trans List.perm_middle)
    · simp only [Msg.from?, List.filter_append, List.filter_cons, List.append_assoc] at this ⊢
      simpa [hs] using this
  · have h0 := h m.src
    simp only [Msg.from?, List.filter_append, List.filter_cons, decide_true, ite_true, List.append_assoc,
      List.cons_append] at h0
    obtain ⟨c1, c2, hc, h1, h2⟩ := List.filter_eq_append_iff.1 h0
    obtain ⟨d1, d2, hd, h3, _, h4⟩ := List.filter_eq_cons_iff.1 h2
    have h3' : d1.filter (·.src = m.src) = [] := by rw [List.filter_eq_nil_iff]; exact h3
    subst hc; subst hd
    refine ⟨c1 ++ d1, d2, by simp, fun _ => ⟨by simp [Msg.from?, h1, h3'], h4⟩, fun s => ?_⟩
    have := h s
    by_cases hs : m.src = s
    · subst hs
      simp only [Msg.from?, List.filter_append, List.append_assoc, h1, h3', h4, List.nil_append]
    · simp only [Msg.from?, List.filter_append, List.filter_cons, List.append_assoc] at this ⊢
      simpa [hs] using this
  · exact absurd rfl hβ

theorem CanTake.weaken {β β' : Buf} {acc b m b'} (h : CanTake β acc b m b') (hβ : β.le β') :
    CanTake β' acc b m b' := by
  obtain ⟨l, r, h1, h2, h3, h4⟩ := h
  refine ⟨l, r, h1, h2, h3, ?_⟩
  cases β <;> cases β' <;> simp only [Buf.le] at hβ <;> simp only at h4 ⊢
  · exact h4
  · exact fun x hx _ => h4 x hx
  · exact h4

theorem CanTake.ext {β : Buf} {acc p b1 b2 m b1'} (h : CanTake β acc b1 m b1') (hs : BufSim β p b1 b2) :
    ∃ b2', CanTake β acc b2 m b2' ∧ BufSim β p b1' b2' := by
  by_cases hβ : β = .queue
  · subst hβ
    obtain ⟨h1, h2⟩ := hs
    subst h1; exact ⟨b1', h, rfl, h2⟩
  · obtain ⟨l, r, h1, h2, h3, h4⟩ := h
    subst h1; subst h2
    obtain ⟨l', r', h5, h6, h7⟩ := hs.split hβ
    refine ⟨l' ++ r', ⟨l', r', h5, rfl, h3, ?_⟩, h7⟩
    cases β
    · trivial
    · intro x hx hxs
      have : x ∈ Msg.from? m.src l' := by simp [Msg.from?, hx, hxs]
      rw [(h6 rfl).1] at this
      exact h4 x (List.mem_filter.1 this).1 hxs
    · exact absurd rfl hβ

theorem NetB.ext {β : Buf} {f p b1 b2 b1'} (h : NetB f b1 b1') (hs : BufSim β p b1 b2) :
    ∃ b2', NetB f b2 b2' ∧ BufSim β p b1' b2' := by
  by_cases hβ : β = .queue
  · subst hβ
    obtain ⟨h1, h2⟩ := hs
    subst h1; exact ⟨b1', h, rfl, h2⟩
  cases h with
  | @lose l m r =>
    obtain ⟨l', r', h5, _, h7⟩ := hs.split hβ
    subst h5; exact ⟨_, .lose, h7⟩
  | @dup l m r1 r2 =>
    obtain ⟨l', r', h5, h6, h7⟩ := hs.split hβ
    subst h5
    cases β
    · refine ⟨_, @NetB.dup l' m [] r', fun s => ?_⟩
      have := h7 s
      by_cases hs : m.src = s
      · subst hs
        simp only [Msg.from?, List.filter_append, List.filter_cons, decide_true, ite_true, List.append_assoc,
          List.cons_append, List.filter_nil, List.nil_append] at this ⊢
        refine List.perm_middle.trans ((List.perm_middle.cons m).trans ?_)
        refine .trans ?_ List.perm_middle.symm
        refine List.Perm.cons m ?_
        rw [← List.append_assoc]
        refine .trans ?_ List.perm_middle.symm
        refine List.Perm.cons m ?_
        simpa using this
      · simp only [Msg.from?, List.filter_append, List.filter_cons, List.append_assoc] at this ⊢
        simpa [hs] using this
    · obtain ⟨h8, h9⟩ := h6 rfl
      simp only [Msg.from?, List.filter_append, List.append_assoc] at h9
      obtain ⟨u, v, hr, h10, h11⟩ := List.filter_eq_append_iff.1 h9
      subst hr
      refine ⟨_, @NetB.dup l' m u v, fun s => ?_⟩
      have := h7 s
      by_cases hs : m.src = s
      · subst hs
        simp only [Msg.from?] at h8
        simp only [Msg.from?, List.filter_append, List.filter_cons, decide_true, ite_true, List.append_assoc,
          List.cons_append, h8, h10, h11]
      · simp only [Msg.from?, List.filter_append, List.filter_cons, List.append_assoc] at this ⊢
        simpa [hs] using this
    · exact absurd rfl hβ

theorem BufSim.mem {β p b1 b2} (h : BufSim β p b1 b2) (hp : ∀ s, p s = []) {m : Msg} : m ∈ b2 ↔ m ∈ b1 := by
  cases β
  · have := h m.src
    rw [hp, List.append_nil] at this
    have := this.mem_iff (a := m)
    simpa [Msg.from?] using this
  · have := h m.src
    rw [hp, List.append_nil] at this
    have : m ∈ Msg.from? m.src b2 ↔ m ∈ Msg.from? m.src b1 := by rw [this]
    simpa [Msg.from?] using this
  · rw [h.1]

theorem BufSim.bufEq {β p b1 b2} (h : BufSim β p b1 b2) (hp : ∀ s, p s = []) : BufEq β b1 b2 := by
  cases β
  · refine List.perm_iff_count.2 (fun m => ?_)
    have := (h m.src)
    rw [hp, List.append_nil] at this
    have := this.count_eq m
    simp only [Msg.from?] at this
    rw [List.count_filter (by simp), List.count_filter (by simp)] at this
    exact this.symm
  · intro s
    have := h s
    rw [hp, List.append_nil] at this; exact this.symm
  · exact h.1.symm

/-! ### the simulation -/

variable {P : Prog} {β : Kind → Buf}

theorem loc_conv {a r r2} (h : Loc P a r r2) : Loc (P.withBuf β) a r r2 := by
  cases h
  case assign h1 h2 => exact .assign h1 h2
  case choose h1 h2 h3 => exact .choose h1 h2 h3
  case assert h1 h2 => exact .assert h1 h2
  case assume h1 h2 => exact .assume h1 h2
  case ite h1 h2 => exact .ite h1 h2
  case whileT h1 h2 => exact .whileT h1 h2
  case whileF h1 h2 => exact .whileF h1 h2
  case receive h1 => exact .receive h1
  case goto h1 => exact .goto (P := P.withBuf β) h1
  case enterNow h1 h2 h3 => exact .enterNow (P := P.withBuf β) h1 h2 h3
  case enterIn h1 h2 h3 h4 => exact .enterIn (P := P.withBuf β) h1 h2 h3 h4
  case raiseOn h1 h2 h3 => exact .raiseOn (P := P.withBuf β) h1 h2 h3
  case raiseIgnore h1 h2 h3 h4 => exact .raiseIgnore (P := P.withBuf β) h1 h2 h3 h4
  case raiseHalt h1 h2 h3 h4 h5 h6 => exact .raiseHalt (P := P.withBuf β) h1 h2 h3 h4 h5 h6
  case halt h1 => exact .halt (P := P.withBuf β) h1
  case haltNow h1 => exact .haltNow h1
  case fin h1 => exact .fin h1
  case endSeg h1 => exact .endSeg (P := P.withBuf β) h1

theorem go_conv {a r k r2} (h : Go P a r k r2) : Go (P.withBuf β) a r k r2 := by
  cases h
  case entry h1 h2 => exact .entry (P := P.withBuf β) h1 h2
  case takeOn h1 h2 => exact .takeOn (P := P.withBuf β) h1 h2
  case takeIgnore h1 h2 h3 => exact .takeIgnore (P := P.withBuf β) h1 h2 h3
  case takeHalt h1 h2 h3 h4 => exact .takeHalt (P := P.withBuf β) h1 h2 h3 h4
  case resume h1 h2 => exact .resume h1 h2
  case resumeHalt h1 h2 h3 => exact .resumeHalt h1 h2 h3
  case idleReady h1 h2 => exact .idleReady (P := P.withBuf β) h1 h2
  case idleWait h1 => exact .idleWait h1
  case act h1 h2 h3 => exact .act (P := P.withBuf β) h1 h2 h3
  case restartEntry h1 h2 h3 => exact .restartEntry (P := P.withBuf β) h1 h2 h3
  case restart h1 h2 h3 => exact .restart (P := P.withBuf β) h1 h2 h3

theorem split_conv {k} (hβ : ∀ k, (P.kind k).buf.le (β k)) (h : ¬ split P k) : ¬ split (P.withBuf β) k := by
  rintro (h' | h')
  · have h1 := hβ k
    have h' : β k = .queue := h'
    rw [h'] at h1
    cases h2 : (P.kind k).buf <;> rw [h2] at h1
    · exact h1
    · exact h1
    · exact h (.inl h2)
  · exact h (.inr h')

theorem act_conv (hβ : ∀ k, (P.kind k).buf.le (β k)) {kd S a r e r2} (h : Act P kd S a r e r2) :
    Act (P.withBuf β) kd S a r e r2 ∨
    ∃ m t κ k, r2 = { r with st := .put m t κ } ∧ e.del = none ∧ e.new = none ∧ e.flt = none ∧ m.src = a ∧ kd t = some k ∧
      ¬ split (P.withBuf β) k ∧
      Act (P.withBuf β) kd S a r { e with del := some (m, t) } { r with st := .run κ .done } := by
  cases h
  case loc h => exact .inl (.loc (loc_conv h))
  case assertS h1 h2 => exact .inl (.assertS h1 h2)
  case assumeS h1 h2 => exact .inl (.assumeS h1 h2)
  case send h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    exact .inl (.send (P := P.withBuf β) h1 h2 h3 h4 h5 h6 h7 h8 h9 (split_conv hβ h10))
  case sendSplit k h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    by_cases hs : split (P.withBuf β) k
    · exact .inl (.sendSplit (P := P.withBuf β) h1 h2 h3 h4 h5 h6 h7 h8 h9 hs)
    · exact .inr ⟨_, _, _, k, rfl, rfl, rfl, rfl, rfl, h4, hs,
        .send (P := P.withBuf β) h1 h2 h3 h4 h5 h6 h7 h8 h9 hs⟩
  case put h1 => exact .inl (.put h1)
  case announce h1 h2 h3 h4 h5 => exact .inl (.announce (P := P.withBuf β) h1 h2 h3 h4 h5)
  case new h1 h2 h3 => exact .inl (.new (P := P.withBuf β) h1 h2 h3)
  case crash h1 h2 => exact .inl (.crash (P := P.withBuf β) h1 h2)

theorem coderr_conv {kd S a r} (h : CodeErr P kd S a r) : CodeErr (P.withBuf β) kd S a r := by
  cases h
  case send h1 h2 h3 h4 h5 => exact .send (P := P.withBuf β) h1 h2 h3 h4 h5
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
  case raise h1 h2 h3 h4 => exact .raise (P := P.withBuf β) h1 h2 h3 h4
  case sendArg h1 h2 => exact .sendArg h1 h2
  case announce h1 h2 => exact .announce (P := P.withBuf β) h1 h2
  case new h1 h2 => exact .new (P := P.withBuf β) h1 h2

/-- messages from `s` that the second program has already put in the buffer of `t` -/
def early (p : Addr → Option (Msg × Addr)) (t s : Addr) : List Msg :=
  match p s with
  | some (m, t') => if t' = t then [m] else []
  | none => []

/-- status in the two programs -/
def StSim (p : Option (Msg × Addr)) (s1 s2 : Status) : Prop :=
  match p with
  | none => s2 = s1
  | some (m, t) => ∃ κ, s1 = .put m t κ ∧ s2 = .run κ .done

structure RSim (β : Kind → Buf) (p : Addr → Option (Msg × Addr)) (a : Addr) (r1 r2 : Rec) : Prop where
  same : r2 = { r1 with b := r2.b, st := r2.st }
  st : StSim (p a) r1.st r2.st
  buf : r1.st ≠ .halted → BufSim (β r1.kind) (early p a) r1.b r2.b
  halted : r1.st = .halted → r1.b = [] ∧ r2.b = []

/-- the first program is in `c1` and the second in `c2`; `p s` is the message of `s` that is already in
its target's buffer in `c2`, but not yet in `c1` -/
structure Sim (P : Prog) (β : Kind → Buf) (p : Addr → Option (Msg × Addr)) (c1 c2 : Cfg) : Prop where
  old : ∀ a r1, c1.M a = some r1 → ∃ r2, c2.M a = some r2 ∧ RSim β p a r1 r2
  fresh : ∀ a, c1.M a = none → c2.M a = none ∧ p a = none
  tgt : ∀ s m t, p s = some (m, t) → m.src = s ∧ ∃ k, c1.kd t = some k ∧ ¬ split (P.withBuf β) k
  S : c2.S = c1.S
  H : c2.H = c1.H
  φ : c2.φ = c1.φ

theorem Sim.kd {p c1 c2} (h : Sim P β p c1 c2) : c2.kd = c1.kd := by
  funext a
  cases hr : c1.M a with
  | none => simp only [Cfg.kd, hr, (h.fresh a hr).1]
  | some r => obtain ⟨r2, h1, h2⟩ := h.old a r hr; rw [kd_some hr, kd_some h1, h2.same]

theorem halted_sim {q s1 s2} (h : StSim q s1 s2) : s1 = .halted ↔ s2 = .halted := by
  unfold StSim at h
  split at h
  · rw [h]
  · obtain ⟨κ, h1, h2⟩ := h; rw [h1, h2]; simp

/-- two steps of the same machine keep the simulation -/
theorem Sim.app {p p' c1 c2 a r1 r1' r2' e1 e2} (h : Sim P β p c1 c2) (hr1 : c1.M a = some r1)
    (hk : r1'.kind = r1.kind)
    (hnew : ∀ n rn, e1.new = some (n, rn) → c1.M n = none ∧ n ≠ a ∧ rn.b = [] ∧ rn.st ≠ .halted)
    (he : e2.new = e1.new) (hsp : e2.sp = e1.sp) (hh : e2.hist = e1.hist) (hf : e2.flt = e1.flt)
    (hsame : r2' = { r1' with b := r2'.b, st := r2'.st }) (hst : StSim (p' a) r1'.st r2'.st)
    (hb : r1'.st ≠ .halted → BufSim (β r1'.kind) (early p a) r1'.b r2'.b)
    (hhalt : r1'.st = .halted → r1'.b = [] ∧ r2'.b = [])
    (hp : ∀ s, s ≠ a → p' s = p s)
    (hpa : ∀ m t, p' a = some (m, t) → m.src = a ∧ ∃ k, c1.kd t = some k ∧ ¬ split (P.withBuf β) k)
    (hpush : ∀ t x1 x2, x1.st ≠ .halted → x2.st ≠ .halted → (∀ k, c1.kd t = some k → x1.kind = k) →
      BufSim (β x1.kind) (early p t) x1.b x2.b →
      BufSim (β x1.kind) (early p' t) (pushO e1.del t x1).b (pushO e2.del t x2).b) :
    Sim P β p' (c1.app a r1' e1) (c2.app a r2' e2) := by
  have ext := app_kd (c := c1) (r1 := r1') (e := e1) hr1 hk (fun n rn h => (hnew n rn h).1)
  -- pushes on both sides
  have hpush' : ∀ t x1 x2, (x1.st = .halted ↔ x2.st = .halted) → (∀ k, c1.kd t = some k → x1.kind = k) →
      (x1.st ≠ .halted → BufSim (β x1.kind) (early p t) x1.b x2.b) → (x1.st = .halted → x1.b = [] ∧ x2.b = []) →
      (x1.st ≠ .halted → BufSim (β x1.kind) (early p' t) (pushO e1.del t x1).b (pushO e2.del t x2).b) ∧
      (x1.st = .halted → (pushO e1.del t x1).b = [] ∧ (pushO e2.del t x2).b = []) := by
    intro t x1 x2 h1 h2 h3 h4
    refine ⟨fun h5 => hpush t x1 x2 h5 (fun h => h5 (h1.2 h)) h2 (h3 h5), fun h5 => ?_⟩
    have hx : ∀ (d : Option (Msg × Addr)) (x : Rec), x.st = .halted → pushO d t x = x := by
      intro d x hx; unfold pushO; split
      · rw [push_halted hx]; simp
      · rfl
    rw [hx _ _ h5, hx _ _ (h1.1 h5)]; exact h4 h5
  have mk : ∀ {t x1 x2}, x2 = ({ x1 with b := x2.b, st := x2.st } : Rec) → StSim (p' t) x1.st x2.st →
      (∀ k, c1.kd t = some k → x1.kind = k) →
      (x1.st ≠ .halted → BufSim (β x1.kind) (early p t) x1.b x2.b) → (x1.st = .halted → x1.b = [] ∧ x2.b = []) →
      RSim β p' t (pushO e1.del t x1) (pushO e2.del t x2) := by
    intro t x1 x2 h1 h2 h3 h4 h5
    obtain ⟨h6, h7⟩ := hpush' t x1 x2 (halted_sim h2) h3 h4 h5
    refine ⟨?_, by simpa using h2, by simpa using h6, by simpa using h7⟩
    rw [pushO_b e2.del t x2, pushO_b e1.del t x1]
    generalize (pushO e2.del t x2).b = u at *
    rw [h1]
  refine ⟨?_, ?_, ?_, by simp only [Cfg.app, h.S, hsp], by simp only [Cfg.app, h.H, hh],
    by simp only [Cfg.app, h.φ, hf]⟩
  · intro z x hx
    obtain ⟨x0, h0, h7 | h7 | h7⟩ := app_at hx
    · obtain ⟨rfl, rfl⟩ := h7
      rw [h0]
      exact ⟨_, app_self, mk hsame hst (fun k hk' => by rw [kd_some hr1] at hk'; cases hk'; exact hk) hb hhalt⟩
    · obtain ⟨h7, h8⟩ := h7
      obtain ⟨h9, h10, h11, h12⟩ := hnew z x0 h8
      have hpz : p' z = none := by rw [hp z h7]; exact (h.fresh z h9).2
      have hM : (c2.app a r2' e2).M z = some (pushO e2.del z x0) := by
        simp [Cfg.app, newAt, he, h8, h7]
      rw [h0]
      refine ⟨_, hM, mk (by cases x0; rfl) (by rw [hpz]; exact rfl) (fun k hk => by simp [Cfg.kd, h9] at hk)
        (fun _ => BufSim.refl (fun s => ?_)) (fun h => absurd h h12)⟩
      unfold early; split
      · next m t hs =>
        rw [ite_eq_right]; intro h'; subst h'
        obtain ⟨_, k, hk, _⟩ := h.tgt s m t hs
        simp [Cfg.kd, h9] at hk
      · rfl
    · obtain ⟨h7, h8, h9⟩ := h7
      obtain ⟨x2, h10, h11⟩ := h.old z x0 h9
      rw [h0]
      refine ⟨_, app_other h7 (by rw [he]; exact h8) h10, mk h11.same (by rw [hp z h7]; exact h11.st)
        (fun k hk => by rw [kd_some h9] at hk; cases hk; rfl) h11.buf h11.halted⟩
  · intro z hz
    have hza : z ≠ a := by rintro rfl; rw [app_self] at hz; cases hz
    have h1 : c1.M z = none := by
      cases h' : c1.M z with
      | none => rfl
      | some r0 => have := ext z _ (kd_some h'); simp [Cfg.kd, hz] at this
    obtain ⟨h2, h3⟩ := h.fresh z h1
    refine ⟨?_, by rw [hp z hza]; exact h3⟩
    simp only [Cfg.app, hza, ite_false, h1, h2, he] at hz ⊢
    simp only [Option.map_eq_none_iff] at hz ⊢; exact hz
  · intro s m t hs
    by_cases hsa : s = a
    · subst hsa; obtain ⟨h1, k, h2, h3⟩ := hpa m t hs; exact ⟨h1, k, ext t k h2, h3⟩
    · rw [hp s hsa] at hs; obtain ⟨h1, k, h2, h3⟩ := h.tgt s m t hs; exact ⟨h1, k, ext t k h2, h3⟩

theorem app_id {c : Cfg} {a r} (h : c.M a = some r) : c.app a r {} = c := by
  refine cfg_ext ?_ rfl (by simp [Cfg.app]) rfl
  funext z
  simp only [Cfg.app, newAt]
  by_cases hz : z = a
  · subst hz; simp [h, pushO]
  · simp only [hz, ite_false]; show Option.map (fun r => r) _ = _; simp

theorem early_none {p t s} (h : p s = none) : early p t s = [] := by unfold early; rw [h]

/-- every step of the first program is a step of the second, or none -/
theorem Sim.step (hβ : ∀ k, (P.kind k).buf.le (β k)) {p c1 c2 d1 th} (w : WF P c1) (h : Sim P β p c1 c2)
    (s : Step P th c1 d1) :
    ∃ p' d2, (d2 = c2 ∨ Step (P.withBuf β) th c2 d2) ∧ Sim P β p' d1 d2 := by
  cases s with
  | @net _ t r1 f b' hr hb hf =>
    obtain ⟨r2, h2, h3⟩ := h.old t r1 hr
    have hnh : r1.st ≠ .halted := by
      intro hh; rw [(h3.halted hh).1] at hb
      generalize hx : ([] : List Msg) = x at hb
      cases hb <;> simp at hx
    obtain ⟨b2', h4, h5⟩ := hb.ext (h3.buf hnh)
    refine ⟨p, _, .inr (.net h2 h4 (by rw [h.φ]; exact hf)), ?_⟩
    refine h.app (r1' := { r1 with b := b' }) hr rfl (by simp) rfl rfl rfl rfl ?_ h3.st (fun _ => h5)
      (fun h => absurd h hnh) (fun _ _ => rfl) (fun m t h' => h.tgt _ m t h') (fun _ _ _ _ _ _ h => h)
    rw [h3.same]
  | @mach _ a r1 e r1' hr hm hf =>
    obtain ⟨r2, h2, h3⟩ := h.old a r1 hr
    have fa := facts w hr hm
    have hnew : ∀ n rn, e.new = some (n, rn) → c1.M n = none ∧ n ≠ a ∧ rn.b = [] ∧ rn.st ≠ .halted := by
      intro n rn h'
      refine ⟨(fa.newfresh n rn h').1, (fa.newfresh n rn h').2.1, ?_⟩
      obtain ⟨_, _, k, v, h4, _⟩ := (mstep_has hm).2.2.1 n rn h'
      rw [h4]; unfold mkNew; split <;> exact ⟨rfl, by simp⟩
    cases hpa : p a with
    | some x =>
      -- the second program has already delivered; the first is at `put`
      obtain ⟨m, t⟩ := x
      have hst := h3.st
      rw [hpa] at hst
      obtain ⟨κ, hs1, hs2⟩ := hst
      have hsrc := (h.tgt a m t hpa).1
      have hp' : ∀ s, s ≠ a → (fun s => if s = a then none else p s) s = p s := by intro s hs; simp [hs]
      have hpush : ∀ {e1 e2 : Eff}, e1.del = some (m, t) → e2.del = none →
          ∀ t' x1 x2, x1.st ≠ .halted → x2.st ≠ .halted → (∀ k, c1.kd t' = some k → x1.kind = k) →
          BufSim (β x1.kind) (early p t') x1.b x2.b →
          BufSim (β x1.kind) (early (fun s => if s = a then none else p s) t') (pushO e1.del t' x1).b
            (pushO e2.del t' x2).b := by
        intro e1 e2 he1 he2 t' x1 x2 hx1 _ _ hb
        rw [he1, he2]
        by_cases ht : t' = t
        · subst ht
          simp only [pushO, ite_true, push_eq hx1]
          refine hb.late (by rw [hsrc]; simp [early, hpa]) (by rw [hsrc]; simp [early]) (fun s hs => ?_)
          rw [hsrc] at hs; simp [early, hs]
        · simp only [pushO, ht, ite_false]
          refine hb.congr (fun s => ?_)
          by_cases hs : s = a
          · subst hs; simp [early, hpa, Ne.symm ht]
          · simp [early, hs]
      cases hm with
      | take h' _ => cases h' <;> simp_all
      | idle h' _ => cases h' <;> simp_all
      | free h' => cases h' <;> simp_all
      | act h' =>
      cases h'
      case put m' t' κ' h' =>
        rw [hs1] at h'; cases h'
        refine ⟨fun s => if s = a then none else p s, c2, .inl rfl, ?_⟩
        have : Sim P β (fun s => if s = a then none else p s) (c1.app a { r1 with st := .run κ .done } { del := some (m, t) })
            (c2.app a r2 {}) := by
          refine h.app hr rfl (by simp) rfl rfl rfl rfl ?_ ?_ (fun _ => h3.buf (by simp [hs1])) (by simp) hp'
            (by simp) (hpush rfl rfl)
          · have := h3.same; rw [hs2] at this ⊢; exact this
          · simp [StSim, hs2]
        rw [app_id h2] at this; exact this
      case crash h1 h1' =>
        have hk : r2.kind = r1.kind := by rw [h3.same]
        have hA : Act (P.withBuf β) c2.kd c2.S a r2 { del := none, flt := some (.crash r2.kind) } _ :=
          have := Act.crash (P := P.withBuf β) (kd := c2.kd) (S := c2.S) (a := a) (r := r2) (by simp [hs2]) (by simp [hs2])
          by rw [show r2.st.pending = none by rw [hs2]; rfl] at this; exact this
        refine ⟨fun s => if s = a then none else p s, _,
          .inr (.mach h2 (.act hA) (by rw [h.φ, hk]; exact hf)), ?_⟩
        refine h.app hr rfl (by simp) rfl rfl rfl (by rw [hk]) ?_ ?_ (fun _ => h3.buf (by simp [hs1])) (by simp) hp'
          (by simp) (hpush (by rw [hs1]; rfl) rfl)
        · have := h3.same
          generalize r2.b = u at *; generalize r2.st = v at *
          subst this; rfl
        · simp [StSim]
      all_goals simp_all
      case loc h' => cases h' <;> simp_all
    | none =>
      have hst : r2.st = r1.st := by have := h3.st; rw [hpa] at this; exact this
      have hr2 : r2 = { r1 with b := r2.b } := by have := h3.same; rw [hst] at this; exact this
      have hsrc0 : ∀ t, early p t a = [] := fun t => early_none hpa
      have hpush : ∀ t' x1 x2, x1.st ≠ .halted → x2.st ≠ .halted → (∀ k, c1.kd t' = some k → x1.kind = k) →
          BufSim (β x1.kind) (early p t') x1.b x2.b →
          BufSim (β x1.kind) (early p t') (pushO e.del t' x1).b (pushO e.del t' x2).b := by
        intro t' x1 x2 hx1 hx2 _ hb
        cases hd : e.del with
        | none => exact hb
        | some y =>
          obtain ⟨m, t⟩ := y
          simp only [pushO]; split
          · rw [push_eq hx1, push_eq hx2]
            exact hb.push (by rw [(fa.del m t hd).1]; exact hsrc0 t')
          · exact hb
      have fin : ∀ {r2'}, MStep (P.withBuf β) c1.kd c1.S a r2 e r2' → r2' = { r1' with b := r2'.b } →
          (r1'.st ≠ .halted → BufSim (β r1'.kind) (early p a) r1'.b r2'.b) →
          (r1'.st = .halted → r1'.b = [] ∧ r2'.b = []) →
          ∃ p' d2, (d2 = c2 ∨ Step (P.withBuf β) (some a) c2 d2) ∧ Sim P β p' (c1.app a r1' e) d2 := by
        intro r2' h4 h5 h6 h7
        have h8 : r2'.st = r1'.st := by rw [h5]
        refine ⟨p, _, .inr (.mach h2 (by rw [h.kd, h.S]; exact h4) (by rw [h.φ]; exact hf)), ?_⟩
        refine h.app hr fa.kind hnew rfl rfl rfl rfl (by rw [h8]; exact h5) (by rw [hpa]; exact h8) h6 h7
          (fun _ _ => rfl) (fun m t h' => h.tgt a m t h') hpush
      cases hm with
      | @take m r3 b' h' ht =>
        obtain ⟨g1, g2, g3, g4⟩ := go_b h'
        obtain ⟨b2', h4, h5⟩ := (ht.weaken (hβ r1.kind)).ext (h3.buf g1)
        have h6 : MStep (P.withBuf β) c1.kd c1.S a r2 {} { r3 with b := b2', rcv := r1.rcv ++ [m] } := by
          rw [hr2]
          exact MStep.take (P := P.withBuf β) (r := { r1 with b := r2.b }) (r' := { r3 with b := r2.b })
            (go_conv (g4 _)) h4
        exact fin h6 rfl (fun _ => by rw [show ({ r3 with b := b', rcv := r1.rcv ++ [m] } : Rec).kind = r1.kind from (go_same h').1]; exact h5)
          (fun h => absurd h g2)
      | idle h' hacc =>
        obtain ⟨g1, g2, g3, g4⟩ := go_b h'
        have hci : (P.kind r1.kind).canIdle = true := by
          cases hc : (P.kind r1.kind).canIdle with
          | true => rfl
          | false => exact absurd h' (not_idle hc (w.noidle a r1 hr hc) _)
        have he : ∀ s, early p a s = [] := by
          intro s; unfold early; split
          · next m t hs =>
            rw [ite_eq_right]; rintro rfl
            obtain ⟨_, k, hk, hns⟩ := h.tgt s m t hs
            rw [kd_some hr] at hk; cases hk; exact hns (.inr hci)
          · rfl
        have h6 : MStep (P.withBuf β) c1.kd c1.S a r2 {} { r1' with b := r2.b } := by
          rw [hr2]
          refine MStep.idle (P := P.withBuf β) (r := { r1 with b := r2.b }) (go_conv (g4 _)) (fun m hm => ?_)
          exact hacc m (((h3.buf g1).mem he).1 hm)
        exact fin h6 rfl (fun _ => by rw [(go_same h').1, g3]; exact h3.buf g1) (fun h => absurd h g2)
      | free h' =>
        obtain ⟨g1, g2, g3, g4⟩ := go_b h'
        have h6 : MStep (P.withBuf β) c1.kd c1.S a r2 {} { r1' with b := r2.b } := by
          rw [hr2]; exact .free (go_conv (g4 _))
        exact fin h6 rfl (fun _ => by rw [(go_same h').1, g3]; exact h3.buf g1) (fun h => absurd h g2)
      | act h' =>
        rcases act_conv hβ h' with h4 | ⟨m, t, κ, k, h4, h5, h6, h6', h7, h8, h9, h10⟩
        · obtain ⟨g1, g2⟩ := act_b h4
          rcases g2 with ⟨g2, g3, g4⟩ | ⟨g2, g3, g4⟩
          · have h6 : MStep (P.withBuf β) c1.kd c1.S a r2 e r1' := by rw [hr2]; exact .act (g4 _)
            exact fin h6 (by cases r1'; rfl) (fun h => absurd g2 h) (fun _ => ⟨g3, g3⟩)
          · have h6 : MStep (P.withBuf β) c1.kd c1.S a r2 e { r1' with b := r2.b } := by
              rw [hr2]; exact .act (g4 _)
            exact fin h6 rfl (fun _ => by rw [fa.kind, g3]; exact h3.buf g1) (fun h => absurd h g2)
        · -- the first program stops at `put`, the second delivers at once
          obtain ⟨g1, g2⟩ := act_b h10
          rcases g2 with ⟨g2, _⟩ | ⟨g2, g3, g4⟩
          · cases g2
          have h11 : MStep (P.withBuf β) c1.kd c1.S a r2 { e with del := some (m, t) }
              { r1 with st := .run κ .done, b := r2.b } := by rw [hr2]; exact .act (g4 _)
          refine ⟨fun s => if s = a then some (m, t) else p s, _,
            .inr (.mach h2 (by rw [h.kd, h.S]; exact h11) (by simp [h6'])), ?_⟩
          subst h4
          refine h.app hr rfl hnew rfl rfl rfl rfl rfl ?_ (fun _ => h3.buf g1) (by simp) (by intro s hs; simp [hs])
            ?_ ?_
          · simp [StSim]
          · intro m' t' h'; simp at h'; obtain ⟨rfl, rfl⟩ := h'; exact ⟨h7, k, h8, h9⟩
          · intro t' x1 x2 hx1 hx2 hk hb
            rw [h5]
            by_cases ht : t' = t
            · subst ht
              simp only [pushO, ite_true, push_eq hx2]
              refine hb.early (by rw [h7]; exact hsrc0 _) ?_ (by rw [h7]; simp [early]) (fun s hs => ?_)
              · rw [hk k h8]; exact fun h => h9 (.inl h)
              · rw [h7] at hs; simp [early, hs]
            · simp only [pushO, ht, ite_false]
              refine hb.congr (fun s => ?_)
              by_cases hs : s = a
              · subst hs; simp [early, hpa, Ne.symm ht]
              · simp [early, hs]

theorem Sim.reach (hβ : ∀ k, (P.kind k).buf.le (β k)) {c0 : Cfg} (w : WF P c0)
    (hp : ∀ a r, c0.M a = some r → r.st = .halted → r.b = []) {c} (h : (sys P).Reach c0 c) :
    ∃ p c', (sys (P.withBuf β)).Reach c0 c' ∧ Sim P β p c c' := by
  obtain ⟨n, h⟩ := h
  induction n generalizing c with
  | zero =>
    cases h
    refine ⟨fun _ => none, c0, ⟨0, .nil _⟩, ?_, fun a h => ⟨h, rfl⟩, by simp, rfl, rfl, rfl⟩
    intro a r hr
    exact ⟨r, hr, by cases r; rfl, rfl, fun _ => BufSim.refl (fun _ => rfl), fun h => ⟨hp a r hr h, hp a r hr h⟩⟩
  | succ n ih =>
    obtain ⟨d, a, r, _, s⟩ := h.unsnoc
    obtain ⟨p, d', ⟨m, r'⟩, hs⟩ := ih r
    obtain ⟨p', c', h1, h2⟩ := hs.step hβ (w.reach ⟨n, r⟩) s
    rcases h1 with rfl | h1
    · exact ⟨p', c', ⟨m, r'⟩, h2⟩
    · exact ⟨p', c', ⟨m+1, r'.snoc trivial h1⟩, h2⟩

/-- the two configurations differ only in the order inside buffers, as far as `β` cannot see it -/
structure SameUpToOrder (β : Kind → Buf) (c c' : Cfg) : Prop where
  M : ∀ a, match c.M a, c'.M a with
    | some r, some r' => r' = { r with b := r'.b } ∧ BufEq (β r.kind) r.b r'.b
    | none, none => True
    | _, _ => False
  S : c'.S = c.S
  H : c'.H = c.H
  φ : c'.φ = c.φ

/-- **Theorem 3.**  Give some kinds a more liberal buffer (`queue ≤ perSender ≤ bag`).  From the same
start, the new program (1) reaches every quiet configuration of the old one, up to the order inside
buffers, with the same history; (2) fails if the old one can; (3) reaches every end point. -/
theorem theorem3 (hβ : ∀ k, (P.kind k).buf.le (β k)) {c0 : Cfg} (w : WF P c0)
    (hp : ∀ a r, c0.M a = some r → r.st = .halted → r.b = []) :
    (∀ c, (sys P).Reach c0 c → Quiet c →
      ∃ c', (sys (P.withBuf β)).Reach c0 c' ∧ SameUpToOrder β c c') ∧
    ((∃ c a, (sys P).Reach c0 c ∧ Err P a c) →
      ∃ c a, (sys (P.withBuf β)).Reach c0 c ∧ Err (P.withBuf β) a c) ∧
    (∀ c, (sys P).Reach c0 c → EndPoint P c →
      ∃ c', (sys (P.withBuf β)).Reach c0 c' ∧ SameUpToOrder β c c' ∧ EndPoint (P.withBuf β) c') := by
  have quiet : ∀ c, (sys P).Reach c0 c → Quiet c →
      ∃ c', (sys (P.withBuf β)).Reach c0 c' ∧ SameUpToOrder β c c' := by
    intro c h hq
    obtain ⟨p, c', h1, h2⟩ := Sim.reach hβ w hp h
    have hpn : ∀ s, p s = none := by
      intro s
      cases hs : p s with
      | none => rfl
      | some x =>
        obtain ⟨m, t⟩ := x
        cases hr : c.M s with
        | none => rw [(h2.fresh s hr).2] at hs; cases hs
        | some r =>
          obtain ⟨r2, _, h3⟩ := h2.old s r hr
          have := h3.st; rw [hs] at this
          obtain ⟨κ, h4, _⟩ := this
          exact absurd h4 ((hq s r hr).2 _ _ _)
    refine ⟨c', h1, fun a => ?_, h2.S, h2.H, h2.φ⟩
    cases hr : c.M a with
    | none => rw [(h2.fresh a hr).1]; trivial
    | some r =>
      obtain ⟨r2, h3, h4⟩ := h2.old a r hr
      rw [h3]
      have hst : r2.st = r.st := by have := h4.st; rw [hpn a] at this; exact this
      refine ⟨by have := h4.same; rw [hst] at this; exact this, ?_⟩
      by_cases hh : r.st = .halted
      · rw [(h4.halted hh).1, (h4.halted hh).2]; exact BufEq.refl _ _
      · exact (h4.buf hh).bufEq (fun s => early_none (hpn s))
  refine ⟨quiet, ?_, ?_⟩
  · rintro ⟨c, a, h, he⟩
    obtain ⟨p, c', h1, h2⟩ := Sim.reach hβ w hp h
    refine ⟨c', a, h1, ?_⟩
    cases a with
    | none => exact he.elim
    | some a =>
      obtain ⟨r, hr, he⟩ := he
      obtain ⟨r2, h3, h4⟩ := h2.old a r hr
      have hpa : p a = none := by
        cases hs : p a with
        | none => rfl
        | some x =>
          obtain ⟨m, t⟩ := x
          have := h4.st; rw [hs] at this
          obtain ⟨κ, h5, _⟩ := this
          cases he with
          | take h6 _ _ _ _ => rw [h6] at h5; cases h5
          | code h => cases h <;> simp_all
      have hst : r2.st = r.st := by have := h4.st; rw [hpa] at this; exact this
      have hr2 : r2 = { r with b := r2.b } := by have := h4.same; rw [hst] at this; exact this
      refine ⟨r2, h3, ?_⟩
      rw [h2.kd, h2.S, hr2]
      cases he with
      | take h6 h7 h8 h9 h10 =>
        obtain ⟨b2', h11, _⟩ := (h7.weaken (hβ r.kind)).ext (h4.buf (by simp [h6]))
        exact MErr.take (P := P.withBuf β) (r := { r with b := r2.b }) h6 h11 h8 h9 h10
      | code h => exact .code (coderr_conv (coderr_b h _))
  · intro c h he
    obtain ⟨c', h1, h2⟩ := quiet c h he.1
    refine ⟨c', h1, h2, ?_⟩
    have back : ∀ a r', c'.M a = some r' → ∃ r, c.M a = some r ∧ r' = { r with b := r'.b } ∧
        BufEq (β r.kind) r.b r'.b := by
      intro a r' h'
      have := h2.M a
      rw [h'] at this
      cases hr : c.M a with
      | none => rw [hr] at this; exact this.elim
      | some r => rw [hr] at this; exact ⟨r, rfl, this⟩
    refine ⟨fun a r' h' => ?_, fun a r' h' => ?_⟩
    · obtain ⟨r, hr, he', _⟩ := back a r' h'
      rw [he']; exact he.1 a r hr
    · obtain ⟨r, hr, he', hb⟩ := back a r' h'
      obtain ⟨h3, h4, h5, h6⟩ := he.2 a r hr
      generalize r'.b = b' at he' hb
      subst he'
      -- nothing can be taken: then there is no acceptable message at all
      have noacc : ∀ m ∈ r.b, ¬ Acc P r m := by
        have key : ∀ (β : Buf) (acc : Msg → Prop) (b : List Msg), (∃ m ∈ b, acc m) → ∃ m b', CanTake β acc b m b' := by
          intro β acc b
          induction b with
          | nil => rintro ⟨m, hm, _⟩; cases hm
          | cons x b ih =>
            rintro ⟨m, hm, ha⟩
            by_cases hx : acc x
            · exact ⟨x, b, [], b, rfl, rfl, hx, by cases β <;> simp⟩
            · have : m ∈ b := by
                rcases List.mem_cons.1 hm with rfl | h
                · exact absurd ha hx
                · exact h
              obtain ⟨m', b', l, r, h1, h2, h3, h4⟩ := ih ⟨m, this, ha⟩
              refine ⟨m', x :: b', x :: l, r, by simp [h1], by simp [h2], h3, ?_⟩
              cases β
              · trivial
              · intro y hy hs
                rcases List.mem_cons.1 hy with rfl | h
                · exact hx
                · exact h4 y h hs
              · intro y hy
                rcases List.mem_cons.1 hy with rfl | h
                · exact hx
                · exact h4 y h
        intro m hm ha
        obtain ⟨m', b'', h7⟩ := key (P.kind r.kind).buf (Acc P r) r.b ⟨m, hm, ha⟩
        exact h4 m' b'' h7
      have goback : ∀ {r2}, Go (P.withBuf β) a { r with b := b' } .idle r2 → ∃ r2, Go P a r .idle r2 := by
        intro r2 hg
        cases hg
        case idleReady h1 h2 => exact ⟨_, .idleReady h1 h2⟩
        case idleWait h1 => exact ⟨_, .idleWait h1⟩
      refine ⟨h3, ?_, ?_, h6⟩
      · intro m b1 ht
        exact noacc m (hb.mem.2 ht.mem.1) ht.mem.2
      · intro _ r2 hg
        obtain ⟨r3, hg⟩ := goback hg
        exact h5 noacc r3 hg

end P
#print axioms P.theorem3
