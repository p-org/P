/-
Theorem 6: whether the entry code after a `goto` is a segment of its own makes no difference.
`P.apart` is the program in which it always is; `P` decides for each state (`own`).
-/
import PSem.Main
open Classical Reduction
namespace P

/-- the same program, but the entry code after a `goto` is always a segment of its own -/
def Prog.apart (P : Prog) : Prog := { P with kind := fun k => { P.kind k with own := fun _ => true } }

/-- the same status, up to what the machine remembers about its last visible operation (used only
for the stops of C1) -/
inductive StM : Status → Status → Prop
  | refl (s) : StM s s
  | run (κ d d') : StM (.run κ d) (.run κ d')

/-- a machine of `P.apart` (first) and the same machine of `P`: equal, or the second has already
started the entry code that the first is about to run -/
inductive RecSim (P : Prog) (r : Rec) : Rec → Prop
  | same {st'} : StM r.st st' → RecSim P r { r with st := st' }
  | ahead {v x s d} : r.st = .enter v → (P.kind r.kind).entry r.q = some (x, s) →
      RecSim P r { r with st := .run (s ++ [.fin]) d, σ := r.σ.upd x v }

/-- the parameter of entry code is not a durable field -/
def ParamsLocal (P : Prog) : Prop :=
  ∀ k q x s, (P.kind k).entry q = some (x, s) → (P.kind k).durable x = false

variable {P : Prog}

theorem StM.of_run {st κ d} (h : StM (.run κ d) st) : ∃ d', st = .run κ d' := by
  cases h <;> exact ⟨_, rfl⟩
theorem StM.of_not_run {st st'} (h : StM st st') (hn : ∀ κ d, st ≠ .run κ d) : st' = st := by
  cases h
  · rfl
  · exact absurd rfl (hn _ _)
theorem StM.symm {st st'} (h : StM st st') : StM st' st := by
  cases h
  · exact .refl _
  · exact .run _ _ _
theorem StM.pending {st st'} (h : StM st st') : st'.pending = st.pending := by cases h <;> rfl
theorem StM.halted {st st'} (h : StM st st') : st' = .halted ↔ st = .halted := by cases h <;> simp
theorem StM.crashed {st st'} (h : StM st st') : st' = .crashed ↔ st = .crashed := by cases h <;> simp

theorem RecSim.rfl' {r} : RecSim P r r := .same (.refl _)
theorem RecSim.kind {r r'} (h : RecSim P r r') : r'.kind = r.kind := by cases h <;> rfl
theorem RecSim.b {r r'} (h : RecSim P r r') : r'.b = r.b := by cases h <;> rfl

theorem RecSim.setB {r r'} (h : RecSim P r r') (b : List Msg) :
    RecSim P { r with b := b } { r' with b := b } := by
  cases h
  case same h => exact .same (r := { r with b := b }) h
  case ahead h1 h2 => exact .ahead (r := { r with b := b }) h1 h2

theorem RecSim.halted {r r'} (h : RecSim P r r') : r'.st = .halted ↔ r.st = .halted := by
  cases h
  case same h => exact h.halted
  case ahead h1 h2 => simp [h1]

theorem RecSim.pushO {r r'} (h : RecSim P r r') (d z) : RecSim P (pushO d z r) (pushO d z r') := by
  cases d with
  | none => exact h
  | some y =>
    obtain ⟨m, t⟩ := y
    unfold _root_.P.pushO
    dsimp only
    split
    · by_cases hh : r.st = .halted
      · rw [push_halted hh, push_halted (h.halted.2 hh)]; exact h
      · rw [push_eq hh, push_eq (fun x => hh (h.halted.1 x)), h.b]; exact h.setB _
    · exact h

/-! ### the mode does not matter for steps -/

theorem go_not_run {a r k r2} (h : Go P a r k r2) : ∀ κ d, r.st ≠ .run κ d := by
  intro κ d hr; cases h <;> simp_all

theorem loc_mode {a r r2 st'} (h : Loc P a r r2) (hst : StM r.st st') :
    ∃ s2, StM r2.st s2 ∧ Loc P a { r with st := st' } { r2 with st := s2 } := by
  cases h
  case assign h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .assign (r := { r with st := .run _ d' }) rfl h2⟩
  case choose h1 h2 h3 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .choose (r := { r with st := .run _ d' }) rfl h2 h3⟩
  case assert h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .assert (r := { r with st := .run _ d' }) rfl h2⟩
  case assume h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .assume (r := { r with st := .run _ d' }) rfl h2⟩
  case ite h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .ite (r := { r with st := .run _ d' }) rfl h2⟩
  case whileT h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .whileT (r := { r with st := .run _ d' }) rfl h2⟩
  case whileF h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .whileF (r := { r with st := .run _ d' }) rfl h2⟩
  case receive h1 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .receive (r := { r with st := .run _ d' }) rfl ⟩
  case goto h1 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .goto (r := { r with st := .run _ d' }) rfl ⟩
  case raiseOn h1 h2 h3 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .raiseOn (r := { r with st := .run _ d' }) rfl h2 h3⟩
  case raiseIgnore h1 h2 h3 h4 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .raiseIgnore (r := { r with st := .run _ d' }) rfl h2 h3 h4⟩
  case raiseHalt h1 h2 h3 h4 h5 h6 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .raiseHalt (r := { r with st := .run _ d' }) rfl h2 h3 h4 h5 h6⟩
  case halt h1 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .halt (r := { r with st := .run _ d' }) rfl ⟩
  case haltNow h1 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .haltNow (r := { r with st := .run _ d' }) rfl ⟩
  case fin h1 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .fin (r := { r with st := .run _ d' }) rfl ⟩
  case endSeg h1 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .endSeg (r := { r with st := .run _ d' }) rfl ⟩
  case enterNow h1 h2 h3 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .enterNow (r := { r with st := .run _ d' }) rfl h2 h3⟩
  case enterIn h1 h2 h3 h4 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .enterIn (r := { r with st := .run _ d' }) rfl h2 h3 h4⟩

theorem act_mode {kd S a r e r2 st'} (h : Act P kd S a r e r2) (hst : StM r.st st') :
    ∃ s2, StM r2.st s2 ∧ Act P kd S a { r with st := st' } e { r2 with st := s2 } := by
  cases h
  case loc h => obtain ⟨s2, h1, h2⟩ := loc_mode h hst; exact ⟨s2, h1, .loc h2⟩
  case put h1 =>
    have := hst.of_not_run (by simp [h1]); subst this
    exact ⟨_, .refl _, .put h1⟩
  case crash h1 h2 =>
    refine ⟨_, .refl _, ?_⟩
    rw [← hst.pending]
    exact .crash (r := { r with st := st' }) (fun h => h1 (hst.crashed.1 h)) (fun h => h2 (hst.halted.1 h))
  case assertS h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .assertS (r := { r with st := .run _ d' }) rfl h2⟩
  case assumeS h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .assumeS (r := { r with st := .run _ d' }) rfl h2⟩
  case send h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .send (r := { r with st := .run _ d' }) rfl h2 h3 h4 h5 h6 h7 h8 h9 h10⟩
  case sendSplit h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .sendSplit (r := { r with st := .run _ d' }) rfl h2 h3 h4 h5 h6 h7 h8 h9 h10⟩
  case announce h1 h2 h3 h4 h5 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .announce (r := { r with st := .run _ d' }) rfl h2 h3 h4 h5⟩
  case new h1 h2 h3 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact ⟨_, by first | exact .refl _ | exact .run _ _ _, .new (r := { r with st := .run _ d' }) rfl h2 h3⟩

theorem mstep_mode {kd S a r e r2 st'} (h : MStep P kd S a r e r2) (hst : StM r.st st') :
    ∃ s2, StM r2.st s2 ∧ MStep P kd S a { r with st := st' } e { r2 with st := s2 } := by
  cases h
  case act h => obtain ⟨s2, h1, h2⟩ := act_mode h hst; exact ⟨s2, h1, .act h2⟩
  case take r' b' h h' =>
    have := hst.of_not_run (go_not_run h); subst this
    exact ⟨r'.st, .refl _, .take (r' := r') h h'⟩
  case idle h' h =>
    have := hst.of_not_run (go_not_run h); subst this
    exact ⟨_, .refl _, .idle h h'⟩
  case free h =>
    have := hst.of_not_run (go_not_run h); subst this
    exact ⟨_, .refl _, .free h⟩

theorem coderr_mode {kd S a r st'} (h : CodeErr P kd S a r) (hst : StM r.st st') :
    CodeErr P kd S a { r with st := st' } := by
  cases h
  case assign h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .assign (r := { r with st := .run _ d' }) rfl h2
  case choose h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .choose (r := { r with st := .run _ d' }) rfl h2
  case assert h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .assert (r := { r with st := .run _ d' }) rfl h2
  case assume h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .assume (r := { r with st := .run _ d' }) rfl h2
  case assertS h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .assertS (r := { r with st := .run _ d' }) rfl h2
  case assumeS h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .assumeS (r := { r with st := .run _ d' }) rfl h2
  case ite h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .ite (r := { r with st := .run _ d' }) rfl h2
  case «while» h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .«while» (r := { r with st := .run _ d' }) rfl h2
  case enterNow h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .enterNow (r := { r with st := .run _ d' }) rfl h2
  case raiseArg h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .raiseArg (r := { r with st := .run _ d' }) rfl h2
  case raise h1 h2 h3 h4 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .raise (r := { r with st := .run _ d' }) rfl h2 h3 h4
  case sendArg h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .sendArg (r := { r with st := .run _ d' }) rfl h2
  case send h1 h2 h3 h4 h5 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .send (r := { r with st := .run _ d' }) rfl h2 h3 h4 h5
  case announce h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .announce (r := { r with st := .run _ d' }) rfl h2
  case new h1 h2 =>
    rw [h1] at hst; obtain ⟨d', rfl⟩ := hst.of_run
    exact .new (r := { r with st := .run _ d' }) rfl h2

theorem merr_mode {kd S a r st'} (h : MErr P kd S a r) (hst : StM r.st st') :
    MErr P kd S a { r with st := st' } := by
  cases h
  case code h => exact .code (coderr_mode h hst)
  case take h1 h2 h3 h4 h5 =>
    have := hst.of_not_run (by simp [h1]); subst this
    exact .take h1 h2 h3 h4 h5

/-! ### only the last part of a `goto` depends on `own` -/

theorem go_apart {a r k r2} : Go P.apart a r k r2 ↔ Go P a r k r2 := by
  constructor <;> intro h <;> cases h
  case mp.entry h1 h2 => exact .entry (P := P) h1 h2
  case mp.takeOn h1 h2 => exact .takeOn (P := P) h1 h2
  case mp.takeIgnore h1 h2 h3 => exact .takeIgnore (P := P) h1 h2 h3
  case mp.takeHalt h1 h2 h3 h4 => exact .takeHalt (P := P) h1 h2 h3 h4
  case mp.resume h1 h2 => exact .resume h1 h2
  case mp.resumeHalt h1 h2 h3 => exact .resumeHalt h1 h2 h3
  case mp.idleReady h1 h2 => exact .idleReady (P := P) h1 h2
  case mp.idleWait h1 => exact .idleWait h1
  case mp.act h1 h2 h3 => exact .act (P := P) h1 h2 h3
  case mp.restartEntry h1 h2 h3 => exact .restartEntry (P := P) h1 h2 h3
  case mp.restart h1 h2 h3 => exact .restart (P := P) h1 h2 h3
  case mpr.entry h1 h2 => exact .entry (P := P.apart) h1 h2
  case mpr.takeOn h1 h2 => exact .takeOn (P := P.apart) h1 h2
  case mpr.takeIgnore h1 h2 h3 => exact .takeIgnore (P := P.apart) h1 h2 h3
  case mpr.takeHalt h1 h2 h3 h4 => exact .takeHalt (P := P.apart) h1 h2 h3 h4
  case mpr.resume h1 h2 => exact .resume h1 h2
  case mpr.resumeHalt h1 h2 h3 => exact .resumeHalt h1 h2 h3
  case mpr.idleReady h1 h2 => exact .idleReady (P := P.apart) h1 h2
  case mpr.idleWait h1 => exact .idleWait h1
  case mpr.act h1 h2 h3 => exact .act (P := P.apart) h1 h2 h3
  case mpr.restartEntry h1 h2 h3 => exact .restartEntry (P := P.apart) h1 h2 h3
  case mpr.restart h1 h2 h3 => exact .restart (P := P.apart) h1 h2 h3

/-- the machine is at the last part of a `goto`, after the exit code -/
def AtEnter (r : Rec) : Prop := ∃ q e κ d, r.st = .run (.enterNow q e :: κ) d

theorem loc_apart {a r r2} (hn : ¬ AtEnter r) : Loc P.apart a r r2 ↔ Loc P a r r2 := by
  constructor <;> intro h <;> cases h
  case mp.enterNow h1 _ _ => exact absurd ⟨_, _, _, _, h1⟩ hn
  case mp.enterIn h1 _ _ _ => exact absurd ⟨_, _, _, _, h1⟩ hn
  case mpr.enterNow h1 _ _ => exact absurd ⟨_, _, _, _, h1⟩ hn
  case mpr.enterIn h1 _ _ _ => exact absurd ⟨_, _, _, _, h1⟩ hn
  case mp.assign h1 h2 => exact .assign h1 h2
  case mp.choose h1 h2 h3 => exact .choose h1 h2 h3
  case mp.assert h1 h2 => exact .assert h1 h2
  case mp.assume h1 h2 => exact .assume h1 h2
  case mp.ite h1 h2 => exact .ite h1 h2
  case mp.whileT h1 h2 => exact .whileT h1 h2
  case mp.whileF h1 h2 => exact .whileF h1 h2
  case mp.receive h1 => exact .receive h1
  case mp.goto h1 => exact .goto (P := P) h1
  case mp.raiseOn h1 h2 h3 => exact .raiseOn (P := P) h1 h2 h3
  case mp.raiseIgnore h1 h2 h3 h4 => exact .raiseIgnore (P := P) h1 h2 h3 h4
  case mp.raiseHalt h1 h2 h3 h4 h5 h6 => exact .raiseHalt (P := P) h1 h2 h3 h4 h5 h6
  case mp.halt h1 => exact .halt (P := P) h1
  case mp.haltNow h1 => exact .haltNow h1
  case mp.fin h1 => exact .fin h1
  case mp.endSeg h1 => exact .endSeg (P := P) h1
  case mpr.assign h1 h2 => exact .assign h1 h2
  case mpr.choose h1 h2 h3 => exact .choose h1 h2 h3
  case mpr.assert h1 h2 => exact .assert h1 h2
  case mpr.assume h1 h2 => exact .assume h1 h2
  case mpr.ite h1 h2 => exact .ite h1 h2
  case mpr.whileT h1 h2 => exact .whileT h1 h2
  case mpr.whileF h1 h2 => exact .whileF h1 h2
  case mpr.receive h1 => exact .receive h1
  case mpr.goto h1 => exact .goto (P := P.apart) h1
  case mpr.raiseOn h1 h2 h3 => exact .raiseOn (P := P.apart) h1 h2 h3
  case mpr.raiseIgnore h1 h2 h3 h4 => exact .raiseIgnore (P := P.apart) h1 h2 h3 h4
  case mpr.raiseHalt h1 h2 h3 h4 h5 h6 => exact .raiseHalt (P := P.apart) h1 h2 h3 h4 h5 h6
  case mpr.halt h1 => exact .halt (P := P.apart) h1
  case mpr.haltNow h1 => exact .haltNow h1
  case mpr.fin h1 => exact .fin h1
  case mpr.endSeg h1 => exact .endSeg (P := P.apart) h1

theorem act_apart {kd S a r e r2} (hn : ¬ AtEnter r) : Act P.apart kd S a r e r2 ↔ Act P kd S a r e r2 := by
  constructor <;> intro h <;> cases h
  case mp.loc h => exact .loc ((loc_apart hn).1 h)
  case mpr.loc h => exact .loc ((loc_apart hn).2 h)
  case mp.assertS h1 h2 => exact .assertS h1 h2
  case mp.assumeS h1 h2 => exact .assumeS h1 h2
  case mp.send h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 => exact .send (P := P) h1 h2 h3 h4 h5 h6 h7 h8 h9 h10
  case mp.sendSplit h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 => exact .sendSplit (P := P) h1 h2 h3 h4 h5 h6 h7 h8 h9 h10
  case mp.put h1 => exact .put h1
  case mp.announce h1 h2 h3 h4 h5 => exact .announce (P := P) h1 h2 h3 h4 h5
  case mp.new h1 h2 h3 => exact .new (P := P) h1 h2 h3
  case mp.crash h1 h2 => exact .crash (P := P) h1 h2
  case mpr.assertS h1 h2 => exact .assertS h1 h2
  case mpr.assumeS h1 h2 => exact .assumeS h1 h2
  case mpr.send h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 => exact .send (P := P.apart) h1 h2 h3 h4 h5 h6 h7 h8 h9 h10
  case mpr.sendSplit h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 => exact .sendSplit (P := P.apart) h1 h2 h3 h4 h5 h6 h7 h8 h9 h10
  case mpr.put h1 => exact .put h1
  case mpr.announce h1 h2 h3 h4 h5 => exact .announce (P := P.apart) h1 h2 h3 h4 h5
  case mpr.new h1 h2 h3 => exact .new (P := P.apart) h1 h2 h3
  case mpr.crash h1 h2 => exact .crash (P := P.apart) h1 h2

theorem mstep_apart {kd S a r e r2} (hn : ¬ AtEnter r) :
    MStep P.apart kd S a r e r2 ↔ MStep P kd S a r e r2 := by
  constructor <;> intro h <;> cases h
  case mp.take h h' => exact .take (P := P) (go_apart.1 h) h'
  case mp.idle h' h => exact .idle (P := P) (go_apart.1 h) h'
  case mp.free h => exact .free (go_apart.1 h)
  case mp.act h => exact .act ((act_apart hn).1 h)
  case mpr.take h h' => exact .take (P := P.apart) (go_apart.2 h) h'
  case mpr.idle h' h => exact .idle (P := P.apart) (go_apart.2 h) h'
  case mpr.free h => exact .free (go_apart.2 h)
  case mpr.act h => exact .act ((act_apart hn).2 h)

theorem coderr_apart {kd S a r} : CodeErr P.apart kd S a r ↔ CodeErr P kd S a r := by
  constructor <;> intro h <;> cases h
  case mp.assign h1 h2 => exact .assign h1 h2
  case mp.choose h1 h2 => exact .choose h1 h2
  case mp.assert h1 h2 => exact .assert h1 h2
  case mp.assume h1 h2 => exact .assume h1 h2
  case mp.assertS h1 h2 => exact .assertS h1 h2
  case mp.assumeS h1 h2 => exact .assumeS h1 h2
  case mp.ite h1 h2 => exact .ite h1 h2
  case mp.«while» h1 h2 => exact .«while» h1 h2
  case mp.enterNow h1 h2 => exact .enterNow h1 h2
  case mp.raiseArg h1 h2 => exact .raiseArg h1 h2
  case mp.raise h1 h2 h3 h4 => exact .raise (P := P) h1 h2 h3 h4
  case mp.sendArg h1 h2 => exact .sendArg h1 h2
  case mp.send h1 h2 h3 h4 h5 => exact .send (P := P) h1 h2 h3 h4 h5
  case mp.announce h1 h2 => exact .announce (P := P) h1 h2
  case mp.new h1 h2 => exact .new (P := P) h1 h2
  case mpr.assign h1 h2 => exact .assign h1 h2
  case mpr.choose h1 h2 => exact .choose h1 h2
  case mpr.assert h1 h2 => exact .assert h1 h2
  case mpr.assume h1 h2 => exact .assume h1 h2
  case mpr.assertS h1 h2 => exact .assertS h1 h2
  case mpr.assumeS h1 h2 => exact .assumeS h1 h2
  case mpr.ite h1 h2 => exact .ite h1 h2
  case mpr.«while» h1 h2 => exact .«while» h1 h2
  case mpr.enterNow h1 h2 => exact .enterNow h1 h2
  case mpr.raiseArg h1 h2 => exact .raiseArg h1 h2
  case mpr.raise h1 h2 h3 h4 => exact .raise (P := P.apart) h1 h2 h3 h4
  case mpr.sendArg h1 h2 => exact .sendArg h1 h2
  case mpr.send h1 h2 h3 h4 h5 => exact .send (P := P.apart) h1 h2 h3 h4 h5
  case mpr.announce h1 h2 => exact .announce (P := P.apart) h1 h2
  case mpr.new h1 h2 => exact .new (P := P.apart) h1 h2

theorem merr_apart {kd S a r} : MErr P.apart kd S a r ↔ MErr P kd S a r := by
  constructor <;> intro h <;> cases h
  case mp.code h => exact .code (coderr_apart.1 h)
  case mpr.code h => exact .code (coderr_apart.2 h)
  case mp.take h1 h2 h3 h4 h5 => exact .take (P := P) h1 h2 h3 h4 h5
  case mpr.take h1 h2 h3 h4 h5 => exact .take (P := P.apart) h1 h2 h3 h4 h5

theorem act_crashed {kd S a r e r2} (h : Act P kd S a r e r2) (hc : r2.st = .crashed) :
    Act P.apart kd S a r e r2 := by
  cases h
  case crash h1 h2 => exact .crash (P := P.apart) h1 h2
  case loc h =>
    cases h
    case enterNow => simp only at hc; split at hc <;> cases hc
    all_goals cases hc
  all_goals cases hc

/-- the steps at the last part of a `goto` -/
theorem at_enter {kd S a r e r2 q ex κ d} (h : MStep P kd S a r e r2) (hr : r.st = .run (.enterNow q ex :: κ) d) :
    (Act P kd S a r e r2 ∧ r2.st = .crashed) ∨ (e = {} ∧ ∃ v, ex.ev a r.σ = some v ∧
      ((((P.kind r.kind).entry q = none ∨ (P.kind r.kind).own q = true) ∧
        r2 = { r with q := q, σ := r.reset P, st := if ((P.kind r.kind).entry q).isSome then .enter v else .ready }) ∨
      ∃ x s, (P.kind r.kind).entry q = some (x, s) ∧ (P.kind r.kind).own q = false ∧
        r2 = { r with q := q, σ := (r.reset P).upd x v, st := .run (s ++ [.fin]) d })) := by
  cases h
  case take h h' => exact absurd hr (go_not_run h _ _)
  case idle h' h => exact absurd hr (go_not_run h _ _)
  case free h => exact absurd hr (go_not_run h _ _)
  case act h =>
  cases h
  case crash h1 h2 => exact .inl ⟨.crash h1 h2, rfl⟩
  case loc h =>
    cases h
    case enterNow h1 h2 h3 => rw [hr] at h1; cases h1; exact .inr ⟨rfl, _, h2, .inl ⟨h3, rfl⟩⟩
    case enterIn h1 h2 h3 h4 => rw [hr] at h1; cases h1; exact .inr ⟨rfl, _, h2, .inr ⟨_, _, h3, h4, rfl⟩⟩
    all_goals (rename_i h1; first | (rw [hr] at h1; cases h1) | skip)
    all_goals simp_all
  all_goals simp_all

/-- a step of `P.apart` is the same step of `P`, or none -/
theorem mstep_fwd (hp : ParamsLocal P) {kd S a r r' e r2} (hs : RecSim P r r') (h : MStep P.apart kd S a r e r2) :
    (∃ r2', MStep P kd S a r' e r2' ∧ RecSim P r2 r2') ∨ (e = {} ∧ RecSim P r2 r') := by
  cases hs
  case same st' hst =>
    left
    by_cases hn : AtEnter r
    · obtain ⟨q, ex, κ, d, hr⟩ := hn
      have hst0 := hst
      rw [hr] at hst; obtain ⟨d', rfl⟩ := hst.of_run
      rcases at_enter h hr with ⟨h, hc⟩ | ⟨rfl, v, hv, ⟨_, rfl⟩ | ⟨x, s, _, h4, _⟩⟩
      · cases h
        case crash h1 h2 =>
          have hc := Act.crash (P := P) (kd := kd) (S := S) (a := a)
            (r := { r with st := .run (.enterNow q ex :: κ) d' }) (by simp) (by simp)
          simp only [hr]
          exact ⟨_, .act hc, .rfl'⟩
        case loc h => cases h <;> simp_all <;> (split at hc <;> cases hc)
        all_goals simp_all
      · cases he : (P.kind r.kind).entry q with
        | none =>
          refine ⟨_, .act (.loc (.enterNow (P := P) (r := { r with st := .run _ d' }) rfl hv (.inl he))), ?_⟩
          exact .rfl'
        | some y =>
          obtain ⟨x, s⟩ := y
          cases ho : (P.kind r.kind).own q with
          | true =>
            exact ⟨_, .act (.loc (.enterNow (P := P) (r := { r with st := .run _ d' }) rfl hv (.inr ho))), .rfl'⟩
          | false =>
            refine ⟨_, .act (.loc (.enterIn (P := P) (r := { r with st := .run _ d' }) rfl hv he ho)), ?_⟩
            have he' : (P.apart.kind r.kind).entry q = some (x, s) := he
            simp only [he', Option.isSome_some, ite_true]
            exact .ahead (r := { r with q := q, σ := r.reset P, st := .enter v }) rfl he
      · cases h4
    · obtain ⟨s2, h1, h2⟩ := mstep_mode ((mstep_apart hn).1 h) hst
      exact ⟨_, h2, .same h1⟩
  case ahead v x s d h1 h2 =>
    cases h
    case take h h' => cases h <;> simp_all
    case idle h' h => cases h <;> simp_all
    case free h =>
      cases h
      case entry h3 h4 =>
        rw [h1] at h3; cases h3
        have h4 : (P.kind r.kind).entry r.q = _ := h4
        rw [h2] at h4; cases h4
        exact .inr ⟨rfl, .same (.run _ _ _)⟩
      all_goals simp_all
    case act h =>
      left
      cases h
      case crash h3 h4 =>
        have hd := hp _ _ _ _ h2
        have hc := Act.crash (P := P) (kd := kd) (S := S) (a := a)
          (r := { r with st := .run (s ++ [.fin]) d, σ := r.σ.upd x v }) (by simp) (by simp)
        have hσ : (fun y => if (P.kind r.kind).durable y = true then r.σ.upd x v y else (P.kind r.kind).σ0 y) =
            (fun y => if (P.kind r.kind).durable y = true then r.σ y else (P.kind r.kind).σ0 y) := by
          funext y; split
          · next hy =>
            unfold Store.upd; split
            · next hxy => subst hxy; rw [hd] at hy; cases hy
            · rfl
          · rfl
        dsimp only at hc
        rw [hσ] at hc
        simp only [h1]
        exact ⟨_, .act hc, .rfl'⟩
      case loc h => cases h <;> simp_all
      all_goals simp_all

/-! ### the whole system -/

/-- two configurations with related machines and the same specs, history and faults left -/
structure CSim (R : Rec → Rec → Prop) (c c' : Cfg) : Prop where
  M : ∀ a, (c.M a = none ∧ c'.M a = none) ∨ ∃ r r', c.M a = some r ∧ c'.M a = some r' ∧ R r r'
  S : c'.S = c.S
  H : c'.H = c.H
  φ : c'.φ = c.φ

/-- the same machine, up to the mode -/
def SameRec (r r' : Rec) : Prop := ∃ s, StM r.st s ∧ r' = { r with st := s }

theorem CSim.left {R c c' a r} (h : CSim R c c') (hr : c.M a = some r) : ∃ r', c'.M a = some r' ∧ R r r' := by
  rcases h.M a with ⟨h1, _⟩ | ⟨r1, r', h1, h2, h3⟩
  · rw [hr] at h1; cases h1
  · rw [hr] at h1; cases h1; exact ⟨r', h2, h3⟩
theorem CSim.right {R c c' a r'} (h : CSim R c c') (hr : c'.M a = some r') : ∃ r, c.M a = some r ∧ R r r' := by
  rcases h.M a with ⟨_, h1⟩ | ⟨r, r1, h1, h2, h3⟩
  · rw [hr] at h1; cases h1
  · rw [hr] at h2; cases h2; exact ⟨r, h1, h3⟩
theorem CSim.kd {R c c'} (h : CSim R c c') (hk : ∀ {r r'}, R r r' → r'.kind = r.kind) : c'.kd = c.kd := by
  funext a
  rcases h.M a with ⟨h1, h2⟩ | ⟨r, r', h1, h2, h3⟩
  · simp [Cfg.kd, h1, h2]
  · simp [Cfg.kd, h1, h2, hk h3]

theorem dec_none (φ : Fault → Nat) : dec none φ = φ := by funext g; simp [dec]

/-- one machine moves on both sides, with the same effect -/
theorem CSim.app {R c c' a r r'} {e : Eff} (h : CSim R c c') (hr : R r r')
    (hp : ∀ {r r'} d z, R r r' → R (pushO d z r) (pushO d z r')) (hrfl : ∀ r, R r r) :
    CSim R (c.app a r e) (c'.app a r' e) := by
  refine ⟨fun z => ?_, by simp [Cfg.app, h.S], by simp [Cfg.app, h.H], by simp [Cfg.app, h.φ]⟩
  have key : ∀ o o' : Option Rec, ((o = none ∧ o' = none) ∨ ∃ r r', o = some r ∧ o' = some r' ∧ R r r') →
      ((o.map (pushO e.del z) = none ∧ o'.map (pushO e.del z) = none) ∨
        ∃ r r', o.map (pushO e.del z) = some r ∧ o'.map (pushO e.del z) = some r' ∧ R r r') := by
    rintro o o' (⟨rfl, rfl⟩ | ⟨r, r', rfl, rfl, h⟩)
    · exact .inl ⟨rfl, rfl⟩
    · exact .inr ⟨_, _, rfl, rfl, hp _ _ h⟩
  refine key _ _ ?_
  split
  · exact .inr ⟨_, _, rfl, rfl, hr⟩
  · unfold newAt
    split
    · split
      · exact .inr ⟨_, _, rfl, rfl, hrfl _⟩
      · exact h.M z
    · exact h.M z

/-- only the first side moves, without an effect -/
theorem CSim.app_left {R c c' a r r'} (h : CSim R c c') (h' : c'.M a = some r') (hr : R r r') :
    CSim R (c.app a r {}) c' := by
  refine ⟨fun z => ?_, by simp [Cfg.app, h.S], by simp [Cfg.app, h.H], by simp [Cfg.app, dec_none, h.φ]⟩
  by_cases hz : z = a
  · subst hz; exact .inr ⟨r, r', by simp [Cfg.app], h', hr⟩
  · rcases h.M z with ⟨h1, h2⟩ | ⟨r1, r2, h1, h2, h3⟩
    · exact .inl ⟨by simp [Cfg.app, hz, newAt, h1], h2⟩
    · exact .inr ⟨r1, r2, by simp [Cfg.app, hz, newAt, h1], h2, h3⟩

theorem SameRec.rec {r r'} (h : SameRec r r') : RecSim P r r' := by
  obtain ⟨s, h, rfl⟩ := h; exact .same h
theorem SameRec.rfl' (r) : SameRec r r := ⟨_, .refl _, rfl⟩
theorem SameRec.pushO {r r'} (d z) (h : SameRec r r') : SameRec (pushO d z r) (pushO d z r') := by
  obtain ⟨s, h, rfl⟩ := h
  cases d with
  | none => exact ⟨_, h, rfl⟩
  | some y =>
    obtain ⟨m, t⟩ := y
    unfold _root_.P.pushO
    dsimp only
    split
    · by_cases hh : r.st = .halted
      · rw [push_halted hh, push_halted (r := { r with st := s }) (h.halted.2 hh)]; exact ⟨_, h, rfl⟩
      · rw [push_eq hh, push_eq (r := { r with st := s }) (fun x => hh (h.halted.1 x))]; exact ⟨_, h, rfl⟩
    · exact ⟨_, h, rfl⟩
theorem SameRec.kind {r r'} (h : SameRec r r') : r'.kind = r.kind := by obtain ⟨s, h, rfl⟩ := h; rfl

/-- `P` follows `P.apart`, skipping the separate starts of entry code -/
theorem step_fwd (hp : ParamsLocal P) {t c d c'} (hs : CSim (RecSim P) c c') (h : Step P.apart t c d) :
    (∃ d', Step P t c' d' ∧ CSim (RecSim P) d d') ∨ CSim (RecSim P) d c' := by
  cases h
  case mach a r e r2 hr hm hf =>
    obtain ⟨r', hr', hR⟩ := hs.left hr
    rcases mstep_fwd hp hR hm with ⟨r2', h1, h2⟩ | ⟨rfl, h2⟩
    · refine .inl ⟨_, .mach hr' ?_ (by rw [hs.φ]; exact hf), hs.app h2 (fun _ _ h => h.pushO _ _) (fun _ => .rfl')⟩
      rw [hs.kd RecSim.kind, hs.S]; exact h1
    · exact .inr (hs.app_left hr' h2)
  case net a r f b' hb hr hf =>
    obtain ⟨r', hr', hR⟩ := hs.left hr
    refine .inl ⟨_, .net hr' (by rw [hR.b]; exact hb) (by rw [hs.φ]; exact hf), ?_⟩
    exact hs.app (hR.setB _) (fun _ _ h => h.pushO _ _) (fun _ => .rfl')

theorem err_fwd {t c c'} (hs : CSim (RecSim P) c c') (h : Err P.apart t c) : Err P t c' := by
  cases t with
  | none => exact h
  | some a =>
    obtain ⟨r, hr, h⟩ := h
    obtain ⟨r', hr', hR⟩ := hs.left hr
    refine ⟨r', hr', ?_⟩
    rw [hs.kd RecSim.kind, hs.S]
    have h := merr_apart.1 h
    cases hR
    case same hst => exact merr_mode h hst
    case ahead h1 h2 =>
      cases h
      case take h3 _ _ _ _ => rw [h1] at h3; cases h3
      case code h => cases h <;> simp_all

/-- `P.apart` follows `P`: a `goto` that runs entry code takes two steps -/
theorem step_back {t c d' c'} (hs : CSim SameRec c c') (h : Step P t c' d') :
    ∃ d, (sys P.apart).Reach c d ∧ CSim SameRec d d' := by
  have one : ∀ {t c d}, Step P.apart t c d → (sys P.apart).Reach c d :=
    fun h => ⟨1, .cons trivial h (.nil _)⟩
  cases h
  case net a r' f b' hb hr' hf =>
    obtain ⟨r, hr, s, hst, rfl⟩ := hs.right hr'
    exact ⟨_, one (.net (P := P.apart) hr hb (by rw [← hs.φ]; exact hf)),
      hs.app ⟨s, hst, rfl⟩ (fun d z h => h.pushO d z) SameRec.rfl'⟩
  case mach a r' e r2' hr' hm hf =>
    obtain ⟨r, hr, s, hst, rfl⟩ := hs.right hr'
    rw [hs.kd SameRec.kind, hs.S] at hm
    -- the same step from the machine of `P.apart`
    obtain ⟨s2, h1, h2⟩ := mstep_mode hm (st' := r.st) hst.symm
    have h2 : MStep P c.kd c.S a r e { r2' with st := s2 } := h2
    have hf' : ∀ f, e.flt = some f → 0 < c.φ f := by rw [← hs.φ]; exact hf
    have same : CSim SameRec (c.app a { r2' with st := s2 } e) (c'.app a r2' e) :=
      hs.app ⟨r2'.st, h1.symm, rfl⟩ (fun d z h => h.pushO d z) SameRec.rfl'
    by_cases hn : AtEnter r
    · obtain ⟨q, ex, κ, d, hat⟩ := hn
      rcases at_enter h2 hat with ⟨h, hc⟩ | ⟨rfl, v, hv, ⟨h3, h4⟩ | ⟨x, sx, h3, h4, h5⟩⟩
      · refine ⟨_, one (.mach (P := P.apart) hr (.act ?_) hf'), same⟩
        exact act_crashed h hc
      · refine ⟨_, one (.mach (P := P.apart) hr (.act (.loc ?_)) hf'), same⟩
        rw [h4]
        exact .enterNow (P := P.apart) hat hv (.inr rfl)
      · -- two steps: `enterNow`, then `entry`
        have g1 : Step P.apart (some a) c (c.app a { r with q := q, σ := r.reset P, st := .enter v } {}) := by
          refine .mach (P := P.apart) hr (.act (.loc ?_)) (by simp)
          have := Loc.enterNow (P := P.apart) (a := a) hat hv (.inr rfl)
          have h3' : (P.apart.kind r.kind).entry q = some (x, sx) := h3
          simp only [h3', Option.isSome_some, ite_true] at this
          exact this
        have hr1 : (c.app a { r with q := q, σ := r.reset P, st := .enter v } {}).M a =
            some { r with q := q, σ := r.reset P, st := .enter v } := by simp [Cfg.app]
        have g2 := Step.mach (P := P.apart) hr1
          (.free (.entry (P := P.apart) (v := v) (x := x) (s := sx) rfl h3)) (by simp)
        refine ⟨_, ⟨2, .cons trivial g1 (.cons trivial g2 (.nil _))⟩, ?_⟩
        have hrec : SameRec { r with q := q, σ := (r.reset P).upd x v, st := .run (sx ++ [.fin]) .fresh } r2' := by
          have h6 : r2' = { ({ r2' with st := s2 } : Rec) with st := r2'.st } := rfl
          rw [h5] at h6
          have h7 : s2 = .run (sx ++ [.fin]) d := congrArg Rec.st h5
          rw [h7] at h1
          obtain ⟨d2, h8⟩ := h1.symm.of_run
          exact ⟨r2'.st, by rw [h8]; exact .run _ _ _, h6⟩
        have both := hs.app (a := a) (e := {}) hrec (fun d z h => h.pushO d z) SameRec.rfl'
        refine ⟨fun z => ?_, by simpa [Cfg.app] using both.S, by simpa [Cfg.app] using both.H,
          by simpa [Cfg.app, dec_none] using both.φ⟩
        have := both.M z
        by_cases hz : z = a
        · subst hz; simpa [Cfg.app] using this
        · simpa [Cfg.app, hz, newAt] using this
    · exact ⟨_, one (.mach (P := P.apart) hr ((mstep_apart hn).2 h2) hf'), same⟩

theorem err_back {t c c'} (hs : CSim SameRec c c') (h : Err P t c') : Err P.apart t c := by
  cases t with
  | none => exact h
  | some a =>
    obtain ⟨r', hr', h⟩ := h
    obtain ⟨r, hr, s, hst, rfl⟩ := hs.right hr'
    rw [hs.kd SameRec.kind, hs.S] at h
    exact ⟨r, hr, merr_apart.2 (merr_mode (r := { r with st := s }) (st' := r.st) h hst.symm)⟩

theorem CSim.rfl' {R} (h : ∀ r, R r r) (c : Cfg) : CSim R c c := by
  refine ⟨fun a => ?_, rfl, rfl, rfl⟩
  cases hr : c.M a with
  | none => exact .inl ⟨rfl, rfl⟩
  | some r => exact .inr ⟨r, r, rfl, rfl, h r⟩

theorem CSim.eq {R c c'} (h : CSim R c c') (he : ∀ a r r', c.M a = some r → R r r' → r' = r) : c' = c := by
  have : c'.M = c.M := by
    funext a
    rcases h.M a with ⟨h1, h2⟩ | ⟨r, r', h1, h2, h3⟩
    · rw [h1, h2]
    · rw [h1, h2, he a r r' h1 h3]
  cases c; cases c'
  simp only [Cfg.mk.injEq]
  exact ⟨this, h.S, h.H, h.φ⟩

theorem reach_fwd (hp : ParamsLocal P) {c d c'} (h : (sys P.apart).Reach c d) (hs : CSim (RecSim P) c c') :
    ∃ d', (sys P).Reach c' d' ∧ CSim (RecSim P) d d' := by
  obtain ⟨n, h⟩ := h
  induction h generalizing c' with
  | nil => exact ⟨c', ⟨0, .nil _⟩, hs⟩
  | cons _ s _ ih =>
    rcases step_fwd hp hs s with ⟨d', h1, h2⟩ | h2
    · obtain ⟨e, ⟨n, h3⟩, h4⟩ := ih h2; exact ⟨e, ⟨n+1, .cons trivial h1 h3⟩, h4⟩
    · exact ih h2

theorem reach_trans {Q : Prog} {c d e} (h : (sys Q).Reach c d) (h' : (sys Q).Reach d e) : (sys Q).Reach c e := by
  obtain ⟨n, h⟩ := h
  induction h with
  | nil => exact h'
  | cons _ s _ ih => obtain ⟨n, h1⟩ := ih h'; exact ⟨n+1, .cons trivial s h1⟩

theorem reach_back {c d' c'} (h : (sys P).Reach c' d') (hs : CSim SameRec c c') :
    ∃ d, (sys P.apart).Reach c d ∧ CSim SameRec d d' := by
  obtain ⟨n, h⟩ := h
  induction h generalizing c with
  | nil => exact ⟨c, ⟨0, .nil _⟩, hs⟩
  | cons _ s _ ih =>
    obtain ⟨d, h1, h2⟩ := step_back hs s
    obtain ⟨e, h3, h4⟩ := ih h2
    exact ⟨e, reach_trans h1 h3, h4⟩

theorem endPoint_apart {c} : EndPoint P.apart c ↔ EndPoint P c := by
  constructor <;> rintro ⟨h1, h2⟩ <;> refine ⟨h1, fun a r hr => ?_⟩ <;> obtain ⟨g1, g2, g3, g4⟩ := h2 a r hr
  · exact ⟨g1, g2, fun h r' h' => g3 h r' (go_apart.2 h'), g4⟩
  · exact ⟨g1, g2, fun h r' h' => g3 h r' (go_apart.1 h'), g4⟩

/-- **Theorem 6.**  Compare `P`, where each state decides whether its entry code after a `goto` belongs
to the same segment, with `P.apart`, where it never does.  From any configuration `c0`:
(1) one can fail if and only if the other can;
(2) every quiet configuration that `P` reaches, `P.apart` reaches too, with the same history;
(3) every configuration that `P.apart` reaches with no machine in or before entry code or in the
    middle of a segment, `P` reaches too, with the same history;
(4) both have the same end points. -/
theorem theorem6 (hp : ParamsLocal P) (c0 : Cfg) :
    ((∃ c a, (sys P.apart).Reach c0 c ∧ Err P.apart a c) ↔ ∃ c a, (sys P).Reach c0 c ∧ Err P a c) ∧
    (∀ c, (sys P).Reach c0 c → Quiet c → (sys P.apart).Reach c0 c) ∧
    (∀ c, (sys P.apart).Reach c0 c → Quiet c → (∀ a r v, c.M a = some r → r.st ≠ .enter v) →
      (sys P).Reach c0 c) ∧
    (∀ c, ((sys P.apart).Reach c0 c ∧ EndPoint P.apart c) ↔ ((sys P).Reach c0 c ∧ EndPoint P c)) := by
  have down : ∀ c, (sys P).Reach c0 c → Quiet c → (sys P.apart).Reach c0 c := by
    intro c h hq
    obtain ⟨d, h1, h2⟩ := reach_back h (.rfl' SameRec.rfl' c0)
    have : c = d := by
      refine h2.eq (fun a r r' hr hs => ?_)
      obtain ⟨r1, h3, h4⟩ := h2.left hr
      obtain ⟨s, hst, rfl⟩ := hs
      obtain ⟨s', hst', rfl⟩ := h4
      have := hst'.symm.of_not_run (hq a _ h3).1
      have h5 : s = r.st := hst.of_not_run (by rw [this]; exact (hq a _ h3).1)
      rw [h5]
    rw [this]; exact h1
  have up : ∀ c, (sys P.apart).Reach c0 c → Quiet c → (∀ a r v, c.M a = some r → r.st ≠ .enter v) →
      (sys P).Reach c0 c := by
    intro c h hq he
    obtain ⟨d, h1, h2⟩ := reach_fwd hp h (.rfl' (fun _ => .rfl') c0)
    have : d = c := by
      refine h2.eq (fun a r r' hr hs => ?_)
      cases hs
      case same s hst => rw [hst.of_not_run (hq a r hr).1]
      case ahead h3 _ => exact absurd h3 (he a r _ hr)
    rw [← this]; exact h1
  refine ⟨⟨?_, ?_⟩, down, up, fun c => ⟨?_, ?_⟩⟩
  · rintro ⟨c, a, h, he⟩
    obtain ⟨d, h1, h2⟩ := reach_fwd hp h (.rfl' (fun _ => .rfl') c0)
    exact ⟨d, a, h1, err_fwd h2 he⟩
  · rintro ⟨c, a, h, he⟩
    obtain ⟨d, h1, h2⟩ := reach_back h (.rfl' SameRec.rfl' c0)
    exact ⟨d, a, h1, err_back h2 he⟩
  · rintro ⟨h, he⟩
    exact ⟨up c h he.1 (fun a r v hr => (he.2 a r hr).1 v), endPoint_apart.1 he⟩
  · rintro ⟨h, he⟩
    exact ⟨down c h he.1, endPoint_apart.2 he⟩

end P
#print axioms P.theorem6
