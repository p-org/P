/- Facts about configurations: the simulation order `Le`, commuting effects, the invariant. -/
import PSem.Local
open Classical Reduction
namespace P
variable {P : Prog}

/-! ### records -/

theorem RecEq.refl (r : Rec) : RecEq P r r := ⟨rfl, BufEq.refl _ _⟩
theorem RecEq.kind {r r'} (h : RecEq P r r') : r'.kind = r.kind := by rw [h.1]
theorem RecEq.st {r r'} (h : RecEq P r r') : r'.st = r.st := by rw [h.1]
theorem RecEq.σ {r r'} (h : RecEq P r r') : r'.σ = r.σ := by rw [h.1]
theorem RecEq.trans {r r' r''} (h : RecEq P r r') (h' : RecEq P r' r'') : RecEq P r r'' := by
  obtain ⟨h1, h2⟩ := h
  obtain ⟨h3, h4⟩ := h'
  refine ⟨by rw [h3, h1], h2.trans ?_⟩
  rw [h1] at h4; exact h4

theorem RecEq.push_congr {r r'} (h : RecEq P r r') (m : Msg) : RecEq P (push m r) (push m r') := by
  obtain ⟨h1, h2⟩ := h
  by_cases hs : r.st = .halted
  · rw [push_halted hs, push_halted (by rw [h1]; exact hs)]; exact ⟨h1, h2⟩
  · rw [push_eq hs, push_eq (by rw [h1]; exact hs)]
    refine ⟨?_, h2.append [m]⟩
    rw [h1]

theorem RecEq.pushO_congr {r r'} (h : RecEq P r r') (d z) : RecEq P (pushO d z r) (pushO d z r') := by
  unfold pushO; split
  · split
    · exact h.push_congr _
    · exact h
  · exact h

theorem RecEq.swap {r : Rec} {m1 m2 : Msg} (hs : m1.src ≠ m2.src) (hq : (P.kind r.kind).buf ≠ .queue) :
    RecEq P (push m2 (push m1 r)) (push m1 (push m2 r)) := by
  by_cases h : r.st = .halted
  · rw [push_halted (m := m1) h, push_halted (m := m2) h, push_halted (m := m1) h]
    exact .refl r
  · rw [push_eq (m := m1) h, push_eq (m := m2) h, push_eq (m := m1) (by exact h), push_eq (m := m2) (by exact h)]
    exact ⟨rfl, BufEq.swap hs hq⟩

theorem RecEq.swapO {r : Rec} {d1 d2 z}
    (h : ∀ m1 m2, d1 = some (m1, z) → d2 = some (m2, z) → m1.src ≠ m2.src ∧ (P.kind r.kind).buf ≠ .queue) :
    RecEq P (pushO d2 z (pushO d1 z r)) (pushO d1 z (pushO d2 z r)) := by
  cases d1 with
  | none => exact .refl _
  | some x =>
    cases d2 with
    | none => exact .refl _
    | some y =>
      obtain ⟨m1, t1⟩ := x
      obtain ⟨m2, t2⟩ := y
      simp only [pushO]
      by_cases h1 : z = t1
      · by_cases h2 : z = t2
        · subst h1; subst h2
          simp only [ite_true]
          obtain ⟨h3, h4⟩ := h m1 m2 rfl rfl
          exact .swap h3 h4
        · simp only [h2, ite_false]; exact .refl _
      · simp only [h1, ite_false]; exact .refl _

/-! ### configurations -/

/-- `Le` on one machine -/
def OptEq (P : Prog) (o o' : Option Rec) : Prop :=
  match o, o' with
  | some r, some r' => RecEq P r r'
  | none, none => True
  | _, _ => False

theorem OptEq.refl (o) : OptEq P o o := by cases o; exact trivial; exact RecEq.refl _
theorem OptEq.trans {o o' o''} (h : OptEq P o o') (h' : OptEq P o' o'') : OptEq P o o'' := by
  cases o <;> cases o' <;> cases o'' <;> simp only [OptEq] at *
  exact RecEq.trans h h'
theorem OptEq.map {o o'} (h : OptEq P o o') (d z) : OptEq P (o.map (pushO d z)) (o'.map (pushO d z)) := by
  cases o <;> cases o' <;> simp only [OptEq, Option.map] at *
  exact h.pushO_congr d z

theorem Le.at {c c'} (h : Le P c c') (a) : OptEq P (c.M a) (c'.M a) := h.M a
theorem Le.some {c c' a r} (h : Le P c c') (hr : c.M a = some r) : ∃ r', c'.M a = some r' ∧ RecEq P r r' := by
  have := h.at a
  rw [hr] at this
  cases h' : c'.M a with
  | none => rw [h'] at this; exact this.elim
  | some r' => rw [h'] at this; exact ⟨r', rfl, this⟩
theorem Le.none {c c' a} (h : Le P c c') (hr : c.M a = none) : c'.M a = none := by
  have := h.at a
  rw [hr] at this
  cases h' : c'.M a with
  | none => rfl
  | some r' => rw [h'] at this; exact this.elim
theorem Le.kd {c c'} (h : Le P c c') : c'.kd = c.kd := by
  funext a
  unfold Cfg.kd
  cases hr : c.M a with
  | none => rw [h.none hr]
  | some r => obtain ⟨r', h1, h2⟩ := h.some hr; rw [h1]; simp [h2.kind]

theorem Le.refl (c) : Le P c c :=
  ⟨fun a => OptEq.refl (c.M a), rfl, rfl, fun _ => rfl, fun _ => Nat.le_refl _, fun _ => rfl⟩
theorem Le.trans {c d e} (h : Le P c d) (h' : Le P d e) : Le P c e :=
  ⟨fun a => OptEq.trans (h.at a) (h'.at a), h'.S.trans h.S, h'.Hvis.trans h.Hvis,
   fun a => (h'.Hsrc a).trans (h.Hsrc a), fun f => Nat.le_trans (h.φ f) (h'.φ f),
   fun k => (h.φc k).trans (h'.φc k)⟩

theorem Le.app {c c'} (h : Le P c c') {a r r'} (hr : RecEq P r r') (e : Eff) :
    Le P (c.app a r e) (c'.app a r' e) := by
  refine ⟨fun z => ?_, ?_, ?_, ?_, ?_, ?_⟩
  · refine OptEq.map ?_ e.del z
    by_cases hz : z = a
    · simp only [hz, ite_true]; exact hr
    · simp only [hz, ite_false]
      unfold newAt
      split
      · split
        · exact OptEq.refl _
        · exact h.at z
      · exact h.at z
  · simp only [Cfg.app, h.S]
  · simp only [Cfg.app, List.filter_append, h.Hvis]
  · intro a; simp only [Cfg.app, List.filter_append, h.Hsrc]
  · intro f; have := h.φ f; simp only [Cfg.app, dec]; split <;> omega
  · intro k; have := h.φc k; simp only [Cfg.app, dec]; split <;> omega

/-- Effects at two machines commute. -/
theorem app_comm {c : Cfg} {p q r1 r2 e1 e2} (hpq : p ≠ q)
    (hk1 : c.kd p = some r1.kind) (hk2 : c.kd q = some r2.kind)
    (hn1 : ∀ n rn, e1.new = some (n, rn) → n ≠ p ∧ n ≠ q ∧ ∀ m t, e2.del = some (m, t) → t ≠ n)
    (hn2 : ∀ n rn, e2.new = some (n, rn) → n ≠ p ∧ n ≠ q ∧ ∀ m t, e1.del = some (m, t) → t ≠ n)
    (hnn : ∀ n rn n' rn', e1.new = some (n, rn) → e2.new = some (n', rn') → n ≠ n')
    (hS : ∀ S, e2.sp (e1.sp S) = e1.sp (e2.sp S))
    (hd : ∀ m1 m2 z, e1.del = some (m1, z) → e2.del = some (m2, z) →
      m1.src ≠ m2.src ∧ ∀ k, c.kd z = some k → (P.kind k).buf ≠ .queue)
    (hv : (∀ h ∈ e1.hist, ¬ h.vis P) ∨ (∀ h ∈ e2.hist, ¬ h.vis P))
    (hs : ∀ h1 ∈ e1.hist, ∀ h2 ∈ e2.hist, h1.src ≠ h2.src) :
    Le P ((c.app p r1 e1).app q (pushO e1.del q r2) e2) ((c.app q r2 e2).app p (pushO e2.del p r1) e1) := by
  have nilf : ∀ (f : Entry → Prop) [DecidablePred f] (h1 h2 : List Entry), ((∀ x ∈ h1, ¬ f x) ∨ (∀ x ∈ h2, ¬ f x)) →
      h2.filter f ++ h1.filter f = h1.filter f ++ h2.filter f := by
    intro f _ h1 h2 h
    rcases h with h | h
    · have : h1.filter f = [] := List.filter_eq_nil_iff.2 (by simpa using h)
      rw [this]; simp
    · have : h2.filter f = [] := List.filter_eq_nil_iff.2 (by simpa using h)
      rw [this]; simp
  refine ⟨fun z => ?_, ?_, ?_, ?_, ?_, ?_⟩
  · show OptEq P _ _
    simp only [Cfg.app]
    by_cases hzp : z = p
    · subst hzp
      have : ∀ r, newAt e2.new z (some r) = some r := by
        intro r; unfold newAt; split
        · next n rn h => rw [ite_eq_right (Ne.symm (hn2 n rn h).1)]
        · rfl
      simp only [hpq, ite_true, ite_false, Option.map, this]
      exact RecEq.swapO (fun m1 m2 h1 h2 => ⟨(hd m1 m2 z h1 h2).1, (hd m1 m2 z h1 h2).2 _ hk1⟩)
    by_cases hzq : z = q
    · subst hzq
      have : ∀ r, newAt e1.new z (some r) = some r := by
        intro r; unfold newAt; split
        · next n rn h => rw [ite_eq_right (Ne.symm (hn1 n rn h).2.1)]
        · rfl
      simp only [hzp, ite_true, ite_false, Option.map, this]
      exact RecEq.swapO (fun m1 m2 h1 h2 => ⟨(hd m1 m2 z h1 h2).1, (hd m1 m2 z h1 h2).2 _ hk2⟩)
    simp only [hzp, hzq, ite_false]
    by_cases h1 : ∃ rn, e1.new = some (z, rn)
    · obtain ⟨rn, h1⟩ := h1
      have h2 : newAt e2.new z = id := by
        funext o; unfold newAt; split
        · next n' rn' h => rw [ite_eq_right (hnn _ _ _ _ h1 h)]; rfl
        · rfl
      have h3 : ∀ r, pushO e2.del z r = r := by
        intro r; unfold pushO; split
        · next m t h => rw [ite_eq_right (Ne.symm ((hn1 _ _ h1).2.2 m t h))]
        · rfl
      rw [h2]; simp only [newAt, h1, ite_true, id, Option.map, h3]; exact OptEq.refl _
    have h1' : newAt e1.new z = id := by
      funext o; unfold newAt; split
      · next n' rn' h =>
        rw [ite_eq_right]; · rfl
        intro hz; subst hz; exact h1 ⟨_, h⟩
      · rfl
    by_cases h2 : ∃ rn, e2.new = some (z, rn)
    · obtain ⟨rn, h2⟩ := h2
      have h3 : ∀ r, pushO e1.del z r = r := by
        intro r; unfold pushO; split
        · next m t h => rw [ite_eq_right (Ne.symm ((hn2 _ _ h2).2.2 m t h))]
        · rfl
      rw [h1']; simp only [newAt, h2, ite_true, id, Option.map, h3]; exact OptEq.refl _
    have h2' : newAt e2.new z = id := by
      funext o; unfold newAt; split
      · next n' rn' h =>
        rw [ite_eq_right]; · rfl
        intro hz; subst hz; exact h2 ⟨_, h⟩
      · rfl
    rw [h1', h2']
    cases hr : c.M z with
    | none => exact trivial
    | some r =>
      have hk : c.kd z = some r.kind := by simp [Cfg.kd, hr]
      exact RecEq.swapO (fun m1 m2 h1 h2 => ⟨(hd m1 m2 z h1 h2).1, (hd m1 m2 z h1 h2).2 _ hk⟩)
  · simp only [Cfg.app, hS]
  · simp only [Cfg.app, List.filter_append, List.append_assoc]
    rw [nilf (Entry.vis P) _ _ hv]
  · intro a
    simp only [Cfg.app, List.filter_append, List.append_assoc]
    rw [nilf (fun h => h.src = a)]
    by_cases h : ∃ x ∈ e1.hist, x.src = a
    · obtain ⟨x, hx, hxa⟩ := h
      exact .inr (fun y hy hya => hs x hx y hy (hxa.trans hya.symm))
    · exact .inl (fun x hx hxa => h ⟨x, hx, hxa⟩)
  · intro f; simp only [Cfg.app, dec]; (repeat' split) <;> omega
  · intro k; simp only [Cfg.app, dec]; (repeat' split) <;> omega

/-! ### the invariant -/

def StHas : Status → Addr → Prop
  | .enter v, x => v.has x
  | .put m t _, x => x = t ∨ m.val.has x
  | _, _ => False
/-- the addresses that occur in a machine -/
def RecHas (r : Rec) (x : Addr) : Prop :=
  r.σ.has x ∨ (∃ m ∈ r.b, m.val.has x) ∨ StHas r.st x ∨ ∃ v, r.i = some v ∧ v.has x

def NoIdleSt : Status → Prop
  | .run κ _ => NoIdles κ
  | .put _ _ κ => NoIdles κ
  | .wait cs id κ => id = none ∧ (∀ ev x s, cs ev = some (x, s) → NoIdles s) ∧ NoIdles κ
  | _ => True

/-- Well-formed configurations: every reference is to an existing machine, the next address of
every machine is free, and code comes from the program. -/
structure WF (P : Prog) (c : Cfg) : Prop where
  refs : ∀ a r, c.M a = some r → ∀ x, RecHas r x → (c.kd x).isSome
  fresh : ∀ a r n, c.M a = some r → r.n ≤ n → c.M (n :: a) = none
  fresh' : ∀ a n, a ≠ [] → c.M a = none → c.M (n :: a) = none
  putsrc : ∀ a r m t κ, c.M a = some r → r.st = .put m t κ → m.src = a
  noidle : ∀ a r, c.M a = some r → (P.kind r.kind).canIdle = false → NoIdleSt r.st

theorem upd_has {σ : Store} {y v x} (h : (σ.upd y v).has x) : v.has x ∨ σ.has x := by
  obtain ⟨z, h⟩ := h
  unfold Store.upd at h
  split at h
  · exact .inl h
  · exact .inr ⟨z, h⟩
theorem reset_has {r : Rec} {x} (h : (r.reset P).has x) : r.σ.has x := by
  obtain ⟨z, h⟩ := h
  unfold Rec.reset at h
  split at h
  · exact ⟨z, h⟩
  · exact absurd ⟨z, h⟩ ((P.kind r.kind).σ0_refs x)

theorem loc_has {a r r2} (h : Loc P a r r2) (x) (hx : RecHas r2 x) : RecHas r x ∨ x = a := by
  have hb : ∀ m, m ∈ r2.b → m ∈ r.b := by
    rcases (loc_b h).2 with ⟨_, h2, _⟩ | ⟨_, h2, _⟩ <;> rw [h2] <;> simp
  have hi : ∀ v, r2.i = some v → r.i = some v := by cases h <;> simp
  rcases hx with hx | ⟨m, hm, hx⟩ | hx | ⟨v, hv, hx⟩
  · cases h
    case assign h1 h2 =>
      rcases upd_has hx with hx | hx
      · exact (Expr.loc _ _ _ _ h2 x hx).symm.imp .inl id
      · exact .inl (.inl hx)
    case choose h1 h2 h3 =>
      rcases upd_has hx with hx | hx
      · exact (Choices.loc _ _ _ _ h2 _ h3 x hx).symm.imp .inl id
      · exact .inl (.inl hx)
    case raiseOn h1 h2 h3 =>
      rcases upd_has hx with hx | hx
      · exact (Expr.loc _ _ _ _ h2 x hx).symm.imp .inl id
      · exact .inl (.inl hx)
    case enterNow => exact .inl (.inl (reset_has hx))
    case enterIn h1 h2 h3 h4 =>
      rcases upd_has hx with hx | hx
      · exact (Expr.loc _ _ _ _ h2 x hx).symm.imp .inl id
      · exact .inl (.inl (reset_has hx))
    case endSeg => exact .inl (.inl (reset_has hx))
    all_goals exact .inl (.inl hx)
  · exact .inl (.inr (.inl ⟨m, hb m hm, hx⟩))
  · cases h
    case enterNow h1 h2 h3 =>
      simp only at hx
      split at hx
      · exact (Expr.loc _ _ _ _ h2 x hx).symm.imp .inl id
      · exact hx.elim
    all_goals exact hx.elim
  · exact .inl (.inr (.inr (.inr ⟨v, hi v hv, hx⟩)))

theorem go_has {a r k r2} (h : Go P a r k r2) (hk : ∀ m, k = .take m → m ∈ r.b) (x) (hx : RecHas r2 x) :
    RecHas r x := by
  have hb := (go_b h).2.2.1
  rcases hx with hx | ⟨m, hm, hx⟩ | hx | ⟨v, hv, hx⟩
  · cases h
    case entry h1 h2 =>
      rcases upd_has hx with hx | hx
      · exact .inr (.inr (.inl (by rw [h1]; exact hx)))
      · exact .inl hx
    case takeOn m _ _ h1 h2 =>
      rcases upd_has hx with hx | hx
      · exact .inr (.inl ⟨m, hk m rfl, hx⟩)
      · exact .inl hx
    case resume m _ _ _ _ _ h1 h2 =>
      rcases upd_has hx with hx | hx
      · exact .inr (.inl ⟨m, hk m rfl, hx⟩)
      · exact .inl hx
    all_goals exact .inl hx
  · exact .inr (.inl ⟨m, hb ▸ hm, hx⟩)
  · cases h
    case takeIgnore => exact .inr (.inr (.inl hx))
    case restartEntry h1 h2 h3 => exact .inr (.inr (.inr ⟨_, h3, hx⟩))
    all_goals exact hx.elim
  · cases h <;> exact .inr (.inr (.inr ⟨v, hv, hx⟩))

theorem mkNew_has {k v x} (h : RecHas (mkNew P k v) x) : v.has x := by
  unfold mkNew at h
  split at h
  · rcases h with h | ⟨m, h, _⟩ | h | ⟨v', h, h'⟩
    · exact absurd h ((P.kind k).σ0_refs x)
    · cases h
    · exact h
    · cases h; exact h'
  · rcases h with h | ⟨m, h, _⟩ | h | ⟨v', h, h'⟩
    · exact absurd h ((P.kind k).σ0_refs x)
    · cases h
    · exact h.elim
    · cases h
@[simp] theorem mkNew_n {k v} : (mkNew P k v).n = 0 := by unfold mkNew; split <;> rfl
@[simp] theorem mkNew_kind {k v} : (mkNew P k v).kind = k := by unfold mkNew; split <;> rfl
theorem mkNew_st {k v} : (mkNew P k v).st = .enter v ∨ (mkNew P k v).st = .ready := by
  unfold mkNew; split
  · exact .inl rfl
  · exact .inr rfl

/-- where the addresses in the result of a step come from -/
theorem mstep_has {kd S a r e r2} (h : MStep P kd S a r e r2) :
    (∀ x, RecHas r2 x → RecHas r x ∨ x = a ∨ ∃ rn, e.new = some (x, rn)) ∧
    (∀ m t, e.del = some (m, t) → ((∃ κ, r.st = .put m t κ) ∨ m.src = a) ∧
      ((∃ κ, r.st = .put m t κ) ∨ ∃ k, kd t = some k) ∧ ∀ x, m.val.has x → RecHas r x ∨ x = a) ∧
    (∀ n rn, e.new = some (n, rn) → n = r.n :: a ∧ r2.n = r.n + 1 ∧ ∃ k v, rn = mkNew P k v ∧
      ∀ x, v.has x → RecHas r x ∨ x = a) ∧
    (e.new = none → r2.n = r.n) ∧
    (∀ m t κ, r2.st = .put m t κ → m.src = a ∧ ∃ k, kd t = some k) ∧
    (∀ x ∈ e.hist, x.src = a) := by
  have exprhas : ∀ {ex : Expr} {v x}, ex.ev a r.σ = some v → v.has x → RecHas r x ∨ x = a :=
    fun h hx => (Expr.loc _ _ _ _ h _ hx).symm.imp .inl id
  cases h
  case take m r' b' h h' =>
    refine ⟨?_, by simp, by simp, fun _ => (go_same h).2.1, ?_, by simp⟩
    · intro x hx
      refine .inl ?_
      rcases hx with hx | ⟨y, hy, hx⟩ | hx | hx
      · exact go_has h (fun m' e => by cases e; exact h'.mem.1) x (.inl hx)
      · exact .inr (.inl ⟨y, h'.sublist.subset hy, hx⟩)
      · exact go_has h (fun m' e => by cases e; exact h'.mem.1) x (.inr (.inr (.inl hx)))
      · exact go_has h (fun m' e => by cases e; exact h'.mem.1) x (.inr (.inr (.inr hx)))
    · intro m t κ hs; cases h <;> simp_all
  case idle _ h =>
    refine ⟨fun x hx => .inl (go_has h (by simp) x hx), by simp, by simp, fun _ => (go_same h).2.1, ?_, by simp⟩
    intro m t κ hs; cases h <;> simp_all
  case free h =>
    refine ⟨fun x hx => .inl (go_has h (by simp) x hx), by simp, by simp, fun _ => (go_same h).2.1, ?_, by simp⟩
    intro m t κ hs; cases h <;> simp_all
  case act h =>
  cases h
  case loc h =>
    refine ⟨fun x hx => (loc_has h x hx).imp id .inl, by simp, by simp, fun _ => (loc_same h).2.1, ?_, by simp⟩
    intro m t κ hs; cases h
    case enterNow => simp only at hs; split at hs <;> cases hs
    all_goals simp at hs
  case assertS =>
    refine ⟨fun x hx => .inl ?_, by simp, by simp, by simp, by simp, by simp⟩
    rcases hx with hx | hx | hx | hx
    · exact .inl hx
    · exact .inr (.inl hx)
    · exact hx.elim
    · exact .inr (.inr (.inr hx))
  case assumeS =>
    refine ⟨fun x hx => .inl ?_, by simp, by simp, by simp, by simp, by simp⟩
    rcases hx with hx | hx | hx | hx
    · exact .inl hx
    · exact .inr (.inl hx)
    · exact hx.elim
    · exact .inr (.inr (.inr hx))
  case send t p v k h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    refine ⟨fun x hx => .inl ?_, ?_, by simp, by simp, by simp, by simp [Entry.src]⟩
    · rcases hx with hx | hx | hx | hx
      · exact .inl hx
      · exact .inr (.inl hx)
      · exact hx.elim
      · exact .inr (.inr (.inr hx))
    · intro m t' e; cases e; exact ⟨.inr rfl, .inr ⟨k, h4⟩, fun x hx => exprhas h3 hx⟩
  case sendSplit t p v k h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    refine ⟨fun x hx => ?_, by simp, by simp, by simp, ?_, by simp [Entry.src]⟩
    · rcases hx with hx | hx | hx | hx
      · exact .inl (.inl hx)
      · exact .inl (.inr (.inl hx))
      · rcases hx with hx | hx
        · subst hx; exact (exprhas h2 rfl).imp id .inl
        · exact (exprhas h3 hx).imp id .inl
      · exact .inl (.inr (.inr (.inr hx)))
    · intro m t κ e; cases e; exact ⟨rfl, k, h4⟩
  case put m t κ h1 =>
    refine ⟨fun x hx => .inl ?_, ?_, by simp, by simp, by simp, by simp⟩
    · rcases hx with hx | hx | hx | hx
      · exact .inl hx
      · exact .inr (.inl hx)
      · exact hx.elim
      · exact .inr (.inr (.inr hx))
    · intro m t' e; cases e
      exact ⟨.inl ⟨κ, h1⟩, .inl ⟨κ, h1⟩, fun x hx => .inl (.inr (.inr (.inl (by rw [h1]; exact .inr hx))))⟩
  case announce h1 h2 h3 h4 h5 =>
    refine ⟨fun x hx => .inl ?_, by simp, by simp, by simp, by simp, by simp [Entry.src]⟩
    rcases hx with hx | hx | hx | hx
    · exact .inl hx
    · exact .inr (.inl hx)
    · exact hx.elim
    · exact .inr (.inr (.inr hx))
  case new x k e' κ d v h1 h2 h3 =>
    refine ⟨fun y hx => ?_, by simp, ?_, by simp, by simp, by simp [Entry.src]⟩
    · rcases hx with hx | hx | hx | hx
      · rcases upd_has hx with hx | hx
        · cases hx; exact .inr (.inr ⟨_, rfl⟩)
        · exact .inl (.inl hx)
      · exact .inl (.inr (.inl hx))
      · exact hx.elim
      · exact .inl (.inr (.inr (.inr hx)))
    · intro n rn e; cases e; exact ⟨rfl, rfl, k, v, rfl, fun x hx => exprhas h2 hx⟩
  case crash h1 h2 =>
    refine ⟨fun x hx => .inl ?_, ?_, by simp, by simp, by simp, by simp⟩
    · rcases hx with ⟨y, hx⟩ | hx | hx | hx
      · simp only at hx; split at hx
        · exact .inl ⟨y, hx⟩
        · exact absurd ⟨y, hx⟩ ((P.kind r.kind).σ0_refs x)
      · exact .inr (.inl hx)
      · exact hx.elim
      · exact .inr (.inr (.inr hx))
    · intro m t e
      have : ∃ κ, r.st = .put m t κ := by
        generalize r.st = s at e
        cases s <;> simp [Status.pending] at e
        exact ⟨_, by rw [e.1, e.2]⟩
      obtain ⟨κ, h⟩ := this
      exact ⟨.inl ⟨κ, h⟩, .inl ⟨κ, h⟩, fun x hx => .inl (.inr (.inr (.inl (by rw [h]; exact .inr hx))))⟩

theorem noidles_append {a b} (h : NoIdles a) (h' : NoIdles b) : NoIdles (a ++ b) := by
  intro s hs; rcases List.mem_append.1 hs with hs | hs
  · exact h s hs
  · exact h' s hs
theorem noidles_one {s} (h : NoIdle s) : NoIdles [s] := by
  intro x hx; rw [List.mem_singleton] at hx; subst hx; exact h
theorem noidles_cons {s κ} (h : NoIdles (s :: κ)) : NoIdle s ∧ NoIdles κ :=
  ⟨h s (by simp), fun x hx => h x (by simp [hx])⟩

theorem mstep_noidle {kd S a r e r2} (h : MStep P kd S a r e r2) (hi : (P.kind r.kind).canIdle = false)
    (hn : NoIdleSt r.st) : NoIdleSt r2.st := by
  obtain ⟨k1, k2, k3, k4, k5, k6⟩ := (P.kind r.kind).canIdle_ok hi
  have go : ∀ {k r'}, Go P a r k r' → NoIdleSt r'.st := by
    intro k r' h
    cases h
    case entry h1 h2 => exact noidles_append (k2 _ _ _ h2) (noidles_one .fin)
    case takeOn h1 h2 => exact k4 _ _ _ _ h2
    case takeIgnore => exact hn
    case takeHalt => exact noidles_one .halt
    case resume h1 h2 => rw [h1] at hn; exact noidles_append (hn.2.1 _ _ _ h2) hn.2.2
    case resumeHalt => exact noidles_one (.raise _ _)
    case idleReady h1 h2 => rw [k1] at h2; cases h2
    case idleWait h1 => rw [h1] at hn; cases hn.1
    case act h1 h2 h3 => exact k6 _ _ _ _ h2
    case restartEntry => exact trivial
    case restart h1 h2 h3 => exact k5 _ h2
  cases h
  case take h _ => have := go h; exact this
  case idle _ h => exact go h
  case free h => exact go h
  case act h =>
  cases h
  case loc h =>
    cases h
    case ite h1 h2 =>
      rw [h1] at hn; obtain ⟨h3, h4⟩ := noidles_cons hn
      cases h3; refine noidles_append ?_ h4; split <;> assumption
    case whileT h1 h2 =>
      rw [h1] at hn; have h3 := (noidles_cons hn).1
      cases h3; exact noidles_append (by assumption) hn
    case receive h1 =>
      rw [h1] at hn; obtain ⟨h3, h4⟩ := noidles_cons hn
      cases h3; exact ⟨rfl, by assumption, h4⟩
    case goto h1 => exact noidles_append (k3 _) (noidles_one (.enterNow _ _))
    case halt h1 => exact noidles_append (k3 _) (noidles_one .haltNow)
    case enterNow => simp only; split <;> exact trivial
    case enterIn h1 h2 h3 h4 => exact noidles_append (k2 _ _ _ h3) (noidles_one .fin)
    case raiseOn h1 h2 h3 => exact k4 _ _ _ _ h3
    case raiseIgnore => intro s hs; cases hs
    case raiseHalt => exact noidles_one .halt
    case haltNow => exact trivial
    case endSeg => exact trivial
    case assign h1 _ => rw [h1] at hn; exact (noidles_cons hn).2
    case choose h1 _ _ => rw [h1] at hn; exact (noidles_cons hn).2
    case assert h1 _ => rw [h1] at hn; exact (noidles_cons hn).2
    case assume h1 _ => rw [h1] at hn; exact (noidles_cons hn).2
    case whileF h1 _ => rw [h1] at hn; exact (noidles_cons hn).2
    case fin h1 => rw [h1] at hn; exact (noidles_cons hn).2
  case put h1 => rw [h1] at hn; exact hn
  case crash => exact trivial
  case assertS h1 _ => rw [h1] at hn; exact (noidles_cons hn).2
  case assumeS h1 _ => rw [h1] at hn; exact (noidles_cons hn).2
  case send h1 _ _ _ _ _ _ _ _ _ => rw [h1] at hn; exact (noidles_cons hn).2
  case sendSplit h1 _ _ _ _ _ _ _ _ _ => rw [h1] at hn; exact (noidles_cons hn).2
  case announce h1 _ _ _ _ => rw [h1] at hn; exact (noidles_cons hn).2
  case new h1 _ _ => rw [h1] at hn; exact (noidles_cons hn).2

end P
