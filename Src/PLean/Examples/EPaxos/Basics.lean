/-
EPaxos*: what the proofs share. Lemmas about sets, maps and the model's functions; the
initial worlds; a name for each invariant of a lemma; and the commands that state an
obligation.
-/
import Examples.EPaxos.Model

namespace EPaxos
open PLean Std.WP

/-! ## Conditionals -/

theorem if_pos' {α : Type} {p : Prop} [Decidable p] (h : p) {a b : α} :
    (if p then a else b) = a := by simp [h]

theorem if_neg' {α : Type} {p : Prop} [Decidable p] (h : ¬ p) {a b : α} :
    (if p then a else b) = b := by simp [h]

/-! ## Sets, maps and folds -/

section Sets
variable {T : Type} [DecidableEq T]

theorem mem_add_iff (s : PSet T) (x y : T) : y ∈ s.add x ↔ y = x ∨ y ∈ s := by
  show (s.add x).mem y = true ↔ y = x ∨ s.mem y = true
  simp [PSet.mem_add]

theorem mem_foldl_add (l : List T) (a : PSet T) (x : T) :
    x ∈ l.foldl (fun acc y => acc.add y) a ↔ x ∈ a ∨ x ∈ l := by
  induction l generalizing a with
  | nil => simp
  | cons h t ih =>
    rw [List.foldl_cons, ih, mem_add_iff, List.mem_cons]
    constructor
    · rintro ((rfl | h1) | h2)
      · exact Or.inr (Or.inl rfl)
      · exact Or.inl h1
      · exact Or.inr (Or.inr h2)
    · rintro (h1 | rfl | h2)
      · exact Or.inl (Or.inr h1)
      · exact Or.inl (Or.inl rfl)
      · exact Or.inr h2

theorem mem_support_iff (s : PSet T) (x : T) : x ∈ s.support ↔ x ∈ s := PSet.mem_support s x

omit [DecidableEq T] in
theorem length_filter_add (l : List T) (f : T → Bool) :
    (l.filter f).length + (l.filter fun x => !f x).length = l.length := by
  induction l with
  | nil => rfl
  | cons a l ih => cases h : f a <;> simp [h] <;> omega

/-- Two subsets of `u` share at least what their sizes exceed `u`'s by. -/
theorem card_inter_ge {s t u p : PSet T} (hs : ∀ y, y ∈ s → y ∈ u) (ht : ∀ y, y ∈ t → y ∈ u)
    (hp : ∀ y, y ∈ s → y ∈ t → y ∈ p) : s.card + t.card ≤ u.card + p.card := by
  have hA : (s.support.filter fun y => !t.mem y).length + t.card ≤ u.card := by
    have hnd : ((s.support.filter fun y => !t.mem y) ++ t.support).Nodup := by
      refine List.nodup_append.mpr ⟨(PSet.nodup_support s).filter _, PSet.nodup_support t, ?_⟩
      intro a ha b hb hab
      subst hab
      have h1 := (List.mem_filter.mp ha).2
      have h2 := (PSet.mem_support t a).mp hb
      simp [h2] at h1
    have := PSet.length_le_of_nodup_subset hnd fun y hy => by
      rcases List.mem_append.mp hy with h | h
      · exact (PSet.mem_support u y).mpr (hs y ((PSet.mem_support s y).mp (List.mem_filter.mp h).1))
      · exact (PSet.mem_support u y).mpr (ht y ((PSet.mem_support t y).mp h))
    simpa [PSet.card, List.length_append] using this
  have hB : (s.support.filter fun y => t.mem y).length ≤ p.card := by
    refine PSet.length_le_of_nodup_subset ((PSet.nodup_support s).filter _) fun y hy => ?_
    have h := List.mem_filter.mp hy
    exact (PSet.mem_support p y).mpr (hp y ((PSet.mem_support s y).mp h.1) h.2)
  have := length_filter_add s.support (fun y => t.mem y)
  unfold PSet.card at *
  omega

theorem card_add_of_not_mem (s : PSet T) (x : T) (h : ¬ x ∈ s) : (s.add x).card = s.card + 1 := by
  have hx : s.mem x = false := by
    cases hm : s.mem x with
    | false => rfl
    | true => exact absurd hm h
  rw [PSet.card_add]; simp [hx]

end Sets

section Maps
variable {K V : Type} [DecidableEq K]

theorem mem_of_get {m : PMap K V} {k : K} {v : V} (h : m.get k = some v) : k ∈ m := by
  show (m.get k).isSome = true
  rw [h]; rfl

theorem get_of_mem {m : PMap K V} {k : K} (h : k ∈ m) : ∃ v, m.get k = some v :=
  Option.isSome_iff_exists.mp h

theorem not_mem_of_get_none {m : PMap K V} {k : K} (h : m.get k = none) : ¬ k ∈ m := by
  intro hm
  obtain ⟨v, hv⟩ := get_of_mem hm
  rw [h] at hv; cases hv

theorem get_none_of_not_mem {m : PMap K V} {k : K} (h : ¬ k ∈ m) : m.get k = none := by
  cases hg : m.get k with
  | none => rfl
  | some v => exact absurd (mem_of_get hg) h

end Maps

theorem unionOf_mem (a b : PSet tId) (x : tId) : x ∈ unionOf a b ↔ x ∈ a ∨ x ∈ b := by
  unfold unionOf
  rw [mem_foldl_add, mem_support_iff]

theorem unionInv_mem (a b : PSet tInv) (y : tInv) : y ∈ unionInv a b ↔ y ∈ a ∨ y ∈ b := by
  unfold unionInv
  rw [mem_foldl_add, mem_support_iff]

/-- Membership in a fold whose step adds to the set, for an element `a`, the items `P a`
holds of. (The folds of the model are stated through their step: a `match` written again here
would not be the model's.) -/
theorem mem_foldl_step {α T : Type} [DecidableEq T] (f : PSet T → α → PSet T)
    (P : α → T → Prop) (hf : ∀ acc a x, x ∈ f acc a ↔ x ∈ acc ∨ P a x)
    (l : List α) (init : PSet T) (x : T) :
    x ∈ l.foldl f init ↔ x ∈ init ∨ ∃ a, a ∈ l ∧ P a x := by
  induction l generalizing init with
  | nil => simp
  | cons h t ih =>
    rw [List.foldl_cons, ih, hf]
    constructor
    · rintro ((h1 | h1) | ⟨a, ha, hp⟩)
      · exact Or.inl h1
      · exact Or.inr ⟨h, List.mem_cons.mpr (Or.inl rfl), h1⟩
      · exact Or.inr ⟨a, List.mem_cons.mpr (Or.inr ha), hp⟩
    · rintro (h1 | ⟨a, ha, hp⟩)
      · exact Or.inl (Or.inl h1)
      · rcases List.mem_cons.mp ha with rfl | ha
        · exact Or.inl (Or.inr hp)
        · exact Or.inr ⟨a, ha, hp⟩

/-- The same in one direction, for a property of the items alone. -/
theorem mem_foldl_sub {α T : Type} [DecidableEq T] (f : PSet T → α → PSet T) (P : T → Prop)
    (hf : ∀ acc a y, y ∈ f acc a → y ∈ acc ∨ P y) (l : List α) (init : PSet T) (y : T) :
    y ∈ l.foldl f init → y ∈ init ∨ P y := by
  induction l generalizing init with
  | nil => intro h; exact Or.inl h
  | cons h t ih =>
    rw [List.foldl_cons]
    intro hy
    rcases ih _ hy with h1 | h2
    · exact hf _ _ _ h1
    · exact Or.inr h2

/-- A command the replica knows, whose payload conflicts with `c`, is among `conflictIds`. -/
theorem conflictIds_mem (m : PMap tId tRec) (c : Int) (x : tId) (r : tRec)
    (hr : m.get x = some r) (hc : conflicts r.cmd c = true) : x ∈ conflictIds m c := by
  unfold conflictIds
  rw [mem_foldl_step _ (fun a y => y = a ∧ ∃ r, m.get a = some r ∧ conflicts r.cmd c = true)]
  · refine Or.inr ⟨x, ?_, rfl, r, hr, hc⟩
    rw [mem_support_iff]
    show m.keySet.mem x = true
    rw [PMap.mem_keySet, hr]; rfl
  · intro acc a y
    cases hg : m.get a with
    | none => simp
    | some r0 =>
      by_cases hc0 : conflicts r0.cmd c = true
      · simp only [hc0, ↓reduceIte, mem_add_iff, Option.some.injEq, exists_eq_left', and_true]
        exact or_comm
      · simp [hc0]

/-- The entry line 86 makes of a command `x` with record `r`, if any. -/
def invEntry (i : tId) (c : Int) (d : PSet tId) (x : tId) (r : tRec) : Prop :=
  x ≠ i ∧ ¬ x ∈ d ∧
    if r.phase = tPhase.Committed then r.cmd ≠ 1 ∧ ¬ i ∈ r.dep ∧ conflicts c r.cmd = true
    else r.initCmd ≠ 0 ∧ ¬ i ∈ r.initDep ∧ conflicts c r.initCmd = true

instance (i : tId) (c : Int) (d : PSet tId) (x : tId) (r : tRec) :
    Decidable (invEntry i c d x r) := by
  unfold invEntry; infer_instance

theorem ite_pos_mem {T : Type} [DecidableEq T] {p : Prop} [Decidable p] {a b : PSet T} {y : T}
    (hp : p) (hm : y ∈ (if p then a else b)) : y ∈ a := by
  rwa [ite_eq_left_of_eq_true _ _ (eq_true hp)] at hm

theorem ite_neg_mem {T : Type} [DecidableEq T] {p : Prop} [Decidable p] {a b : PSet T} {y : T}
    (hp : ¬ p) (hm : y ∈ (if p then a else b)) : y ∈ b := by
  rwa [ite_eq_right_of_eq_false _ _ (eq_false hp)] at hm

theorem invalidators_spec (m : PMap tId tRec) (i : tId) (c : Int) (d : PSet tId) (y : tInv)
    (hy : y ∈ invalidators m i c d) :
    ∃ r, m.get y.cid = some r ∧ invEntry i c d y.cid r ∧
      y.com = decide (r.phase = tPhase.Committed) ∧ y.bal = r.abal := by
  unfold invalidators at hy
  refine Or.elim (mem_foldl_sub _ (fun y => ∃ r, m.get y.cid = some r ∧ invEntry i c d y.cid r ∧
      y.com = decide (r.phase = tPhase.Committed) ∧ y.bal = r.abal) ?_ _ _ y hy)
    (fun h => absurd h (by simp [PSet.mem_iff])) id
  intro acc a y h1
  cases hg : m.get a with
  | none => rw [hg] at h1; exact Or.inl h1
  | some r0 =>
    rw [hg] at h1
    dsimp only at h1
    by_cases hc0 : invEntry i c d a r0
    · have h1' := ite_pos_mem hc0 h1
      rcases (mem_add_iff _ _ _).mp h1' with rfl | h1'
      · exact Or.inr ⟨r0, hg, hc0, rfl, rfl⟩
      · exact Or.inl h1'
    · exact Or.inl (ite_neg_mem hc0 h1)

/-! ## The facts that do not depend on the state -/

@[pverifyProof] theorem base_leaders :
    ∀ (g : GW), InitConditions g →
      PostInv "leader_zero" (leader_zero g) ∧ PostInv "leader_owner" (leader_owner g) := by
  intro g _
  refine ⟨?_, ?_⟩
  · show leader_zero g
    intro i; simp [leader]
  · show leader_owner g
    intro i b hb; simp [leader, hb]

@[pverifyProof] theorem base_conflict_facts :
    ∀ (g : GW), InitConditions g →
      PostInv "conflicts_bot" (conflicts_bot g) ∧
        PostInv "conflicts_nop" (conflicts_nop g) ∧
          PostInv "conflicts_symm" (conflicts_symm g) := by
  intro g _
  refine ⟨?_, ?_, ?_⟩
  · show conflicts_bot g
    intro c; simp [conflicts]
  · show conflicts_nop g
    intro c hc; simp [conflicts, hc]
  · show conflicts_symm g
    intro a b
    simp only [conflicts]
    by_cases ha : a = 0 <;> by_cases hb : b = 0 <;> by_cases ha1 : a = 1 <;>
      by_cases hb1 : b = 1 <;> simp [ha, hb, ha1, hb1, Bool.or_comm]

@[pverifyProof] theorem base_set_facts :
    ∀ (g : GW), InitConditions g →
      PostInv "conflict_ids" (conflict_ids g) ∧
        PostInv "invalidators_known" (invalidators_known g) ∧
          PostInv "invalidators_sound" (invalidators_sound g) := by
  intro g _
  refine ⟨?_, ?_, ?_⟩
  · show conflict_ids g
    intro m c x r hr hc
    exact conflictIds_mem m c x r hr hc
  · show invalidators_known g
    intro m i c d y hy
    obtain ⟨r, hr, -⟩ := invalidators_spec m i c d y hy
    exact mem_of_get hr
  · show invalidators_sound g
    intro m i c d y r hy hr
    obtain ⟨r', hr', hent, hcom, hbal⟩ := invalidators_spec m i c d y hy
    have hrr : r' = r := by
      have : m.get y.cid = some r := hr
      rw [hr'] at this; exact Option.some.inj this
    subst hrr
    obtain ⟨h1, h2, h3⟩ := hent
    refine ⟨h1, h2, hbal, ?_, ?_⟩
    · intro hc
      rw [hcom, decide_eq_true_eq] at hc
      rw [ite_eq_left_of_eq_true _ _ (eq_true hc)] at h3
      exact ⟨hc, h3⟩
    · intro hc
      rw [hcom, decide_eq_false_iff_not] at hc
      rw [ite_eq_right_of_eq_false _ _ (eq_false hc)] at h3
      exact ⟨hc, h3⟩

/-! ## The invariants of each lemma

`L.inv : L g → inv g`, for each invariant `inv` of a lemma `L`. -/

open Lean in
/-- `projections L : inv₁ … invₙ` declares `L.invᵢ`, the `i`-th conjunct of `L g`. -/
local macro "projections " lem:ident " : " invs:ident* : command => do
  let n := invs.size
  let mut cmds : Array (TSyntax `command) := #[]
  for j in [0:n] do
    let mut t : TSyntax `term ← `(h)
    for _ in [0:j] do
      t ← `(($t).2)
    if j + 1 < n then
      t ← `(($t).1)
    let name := mkIdent (lem.getId ++ invs[j]!.getId)
    cmds := cmds.push (← `(theorem $name {g : GW} (h : $lem g) : $(invs[j]!) g := $t))
  return ⟨mkNullNode cmds⟩

projections config : replicas_kind env_replica
projections senders : preaccept_from accept_from recover_from validate_from preacceptok_from
  acceptok_from recoverok_from validateok_from pa_acks ac_acks rc_acks
projections routing : submit_to preaccept_to preacceptok_to accept_to acceptok_to commit_to
  recover_to recoverok_to validate_to validateok_to waiting_to decide_preaccept_to
  decide_accept_to start_recover_to decide_recover_to decide_validate_to wait_committed_to
  wait_clear_to wait_waiting_to wait_late_to
projections sizes : bounds
projections leaders : leader_zero leader_owner
projections conflict_facts : conflicts_bot conflicts_nop conflicts_symm
projections set_facts : conflict_ids invalidators_known invalidators_sound
projections owners : pa_owner ac_owner rc_owner ac_start ac_recovery
projections stages : rc_stage ac_ended ended_ac slow_started slow_known fast_done
projections records : rec_bal rec_abal rec_seen rec_pre preaccept_cmd accept_cmd commit_cmd
  validate_cmd recok_cmd recok_pre recok_abal recok_top pa_cmd ac_cmd rc_vcmd rc_pcmd rc_lcmd
  rc_bmax0 rc_validating_pany
projections preaccepts : preaccept_rep preaccept_sub preaccept_value preaccept_deps
projections validations : validate_rep validate_sub validate_value validate_deps
projections inits : init_rep init_sub init_value init_deps
projections prereplies : recok_pre_rep recok_pre_sub recok_pre_value recok_pre_deps
projections candidates : rc_cand_rep rc_cand_sub rc_cand rc_cand_deps
projections values : rec_csub rec_cvalue ac_csub ac_cvalue
projections payloads : accept_csub accept_cvalue commit_csub commit_cvalue recok_csub recok_cvalue
projections kept : rc_vsub rc_vvalue rc_lsub rc_lvalue
projections voters : preok_known preok_recorded preok_deps preok_unique
projections ordering : preok_init preok_order
projections witnesses : acks_replied ac_replied rc_replied rc_lfrom waits_sent inv_from pre_voted
  promise_pre
projections phase1 : pa_self eqs_acks acks_known acks_seen eqs_same udeps_sup pa_fast pa_done
  slow_value slow_deps
projections votes : accept_ballot accept_leader accept_sender accept_value accept_deps vote_known
  vote_recorded own_started own_known own_promised own_vote
projections accepted : accepted_leader accepted_proposed accepted_value accepted_deps
  reply_accepted_leader reply_accepted_proposed reply_accepted_value reply_accepted_deps
projections promises : promise_known promise_recorded promise_unique promise_unique_dep
  promise_unique_init promise_voted promise_voted_deps vote_gap
projections repliers : rc_acks_known rc_acks_promised rc_late_known rc_late_promised
projections recovery : rc_self rc_bmax rc_flags rc_top rc_vfrom rc_v rc_v_deps rc_lead rc_led
  rc_pre_acks rc_pany rc_pre rc_pre_deps rc_not_pre rc_l rc_l_deps rc_llead
projections decisions : commit_leader commit_slow commit_slow_deps commit_fast_known commit_fast
  commit_fast_deps
projections committed : committed_leader committed_slow committed_slow_deps committed_fast_known
  committed_fast committed_fast_deps
projections reported : reply_committed_leader reply_committed_slow reply_committed_slow_deps
  reply_committed_fast_known reply_committed_fast reply_committed_fast_deps
projections evidence : rc_quorum rc_validating out_range out_val done_slow done_quorum
projections outcomes : out_54 out_54_deps out_55 out_55_deps out_56 out_80
projections validated : out_64 out_64_deps out_65 out_66 out_71 out_75
projections belated : out_77 out_77_deps out_78 out_78_deps out_79
projections invalidated : out_71_leader out_71_slow out_71_slow_deps out_71_fast_known out_71_fast
  out_71_fast_deps
projections waiting : waiting_leader waiting_started waiting_validated waiting_stage waits_large
projections entries : validateok_sub entry_ne entry_out entry_rep entry_sub entry_rival
  entry_rival_deps
projections com_entries : entry_com_leader entry_com_slow entry_com_slow_deps entry_com_conf
  entry_com_fast_known entry_com_fast entry_com_fast_deps entry_com_fconf
projections fastpath : fast_own_known fast_own fast_reply
projections safety : decided_proposed fast_proposed agreement

/-! ## A recovery that has not ended

A replica `dst` with a recovery of `k` that has not ended (`stage ≠ 3`) has proposed nothing
at `k`, and it is the coordinator of `k`: so nothing was decided at `k` yet. These are the
facts a step that ends a recovery needs about the proposal it records; given as they are,
each costs the solvers one instance. They are stated for a key `{ cid := i, bal := bal }`, as
a step writes it, and conclude that two keys differ, as a lookup after the step compares
them. -/

/-- The recovery's key is above ballot 0, `dst` is its coordinator, and has no proposal. -/
theorem unended (g : GW) (ho : owners g) (hstg : stages g) (dst : MachineRef)
    (hdst : is_Replica dst g) (k : tKey) (a : tRc)
    (ha : (g.machines dst).fields.Replica_rc.get k = some a) (hne : a.stage ≠ 3) :
    k.bal ≥ 1 ∧ dst = leader k.cid k.bal ∧ ¬ k ∈ (g.machines dst).fields.Replica_ac :=
  ⟨(owners.rc_owner ho ⟨dst⟩ hdst k (mem_of_get ha)).1,
   (owners.rc_owner ho ⟨dst⟩ hdst k (mem_of_get ha)).2,
   fun hm => hne (stages.ac_ended hstg ⟨dst⟩ hdst k a ha hm)⟩

/-- Only the coordinator has a proposal at the recovery's key. -/
theorem sole_holder (g : GW) (ho : owners g) (dst : MachineRef) (hdst : is_Replica dst g) :
    ∀ (l : MachineRef) (k : tKey), is_Replica l g →
      k ∈ (g.machines dst).fields.Replica_rc → k ∈ (g.machines l).fields.Replica_ac → l = dst := by
  intro l k hl hk hm
  have h1 : l = leader k.cid k.bal := (owners.ac_owner ho ⟨l⟩ hl k hm).2
  have h2 : dst = leader k.cid k.bal := (owners.rc_owner ho ⟨dst⟩ hdst k hk).2
  exact h1.trans h2.symm

/-- `unended` for the key of a step, one fact each: a hypothesis that concludes all three is
instantiated for a goal about one of them only. -/
theorem unended_bal (g : GW) (ho : owners g) (hstg : stages g) (dst : MachineRef)
    (hdst : is_Replica dst g) :
    ∀ (i : tId) (bal : Int) (a : tRc),
      (g.machines dst).fields.Replica_rc.get { cid := i, bal := bal } = some a → a.stage ≠ 3 →
      bal ≥ 1 :=
  fun _ _ a ha hne => (unended g ho hstg dst hdst _ a ha hne).1

theorem unended_leader (g : GW) (ho : owners g) (hstg : stages g) (dst : MachineRef)
    (hdst : is_Replica dst g) :
    ∀ (i : tId) (bal : Int) (a : tRc),
      (g.machines dst).fields.Replica_rc.get { cid := i, bal := bal } = some a → a.stage ≠ 3 →
      dst = leader i bal :=
  fun _ _ a ha hne => (unended g ho hstg dst hdst _ a ha hne).2.1

theorem unended_free (g : GW) (ho : owners g) (hstg : stages g) (dst : MachineRef)
    (hdst : is_Replica dst g) :
    ∀ (i : tId) (bal : Int) (a : tRc),
      (g.machines dst).fields.Replica_rc.get { cid := i, bal := bal } = some a → a.stage ≠ 3 →
      ¬ ({ cid := i, bal := bal } : tKey) ∈ (g.machines dst).fields.Replica_ac :=
  fun _ _ a ha hne => (unended g ho hstg dst hdst _ a ha hne).2.2

/-- No `Commit` is of a recovery that has not ended. (The messages of these lemmas are given
by their parts, as the invariants are once normalised, and each concludes that two keys
differ: the key a step's lookup asks for, and the one the step writes at. With the two halves
of the key apart the solvers needed their long attempts.) -/
theorem no_commit_at (g : GW) (ho : owners g) (hstg : stages g) (hdec : decisions g)
    (dst : MachineRef) (hdst : is_Replica dst g) :
    ∀ (id src target : Nat) (b : tCommit),
      g.log id = some { src := src, dst := target, ev := E.eCommit b } →
      ∀ (i : tId) (bal : Int) (a : tRc),
        (g.machines dst).fields.Replica_rc.get { cid := i, bal := bal } = some a → a.stage ≠ 3 →
        ({ cid := b.cid, bal := b.ballot } : tKey) ≠ { cid := i, bal := bal } := by
  intro id src target b hlog i bal a ha hne hk
  obtain ⟨hb, hl, hn⟩ := unended g ho hstg dst hdst _ a ha hne
  have h1 : b.cid = i := congrArg tKey.cid hk
  have h2 : b.ballot = bal := congrArg tKey.bal hk
  have h0 : b.ballot = 0 := (decisions.commit_fast_known hdec ⟨id, src, target, E.eCommit b⟩
    ⟨b, rfl⟩ ⟨dst⟩ hdst hlog (by show dst = leader b.cid b.ballot; rw [h1, h2]; exact hl)
    (by show ¬ ({ cid := b.cid, bal := b.ballot } : tKey) ∈ (g.machines dst).fields.Replica_ac
        rw [hk]; exact hn)).1
  have hb' : bal ≥ 1 := hb
  omega

/-- No committed record is of a recovery that has not ended. -/
theorem no_committed_at (g : GW) (ho : owners g) (hstg : stages g) (hcd : committed g)
    (dst : MachineRef) (hdst : is_Replica dst g) :
    ∀ (x : MachineRef) (j : tId) (rec : tRec), is_Replica x g →
      (g.machines x).fields.Replica_st.get j = some rec → rec.phase = tPhase.Committed →
      ∀ (i : tId) (bal : Int) (a : tRc),
        (g.machines dst).fields.Replica_rc.get { cid := i, bal := bal } = some a → a.stage ≠ 3 →
        ({ cid := j, bal := rec.abal } : tKey) ≠ { cid := i, bal := bal } := by
  intro x j rec hx hr hph i bal a ha hne hk
  obtain ⟨hb, hl, hn⟩ := unended g ho hstg dst hdst _ a ha hne
  have h1 : j = i := congrArg tKey.cid hk
  have h2 : rec.abal = bal := congrArg tKey.bal hk
  have h0 : rec.abal = 0 := (committed.committed_fast_known hcd ⟨x⟩ hx ⟨dst⟩ hdst j rec hr hph
    (by show dst = leader j rec.abal; rw [h1, h2]; exact hl)
    (by show ¬ ({ cid := j, bal := rec.abal } : tKey) ∈ (g.machines dst).fields.Replica_ac
        rw [hk]; exact hn)).1
  have hb' : bal ≥ 1 := hb
  omega

/-- No reply reports a record committed at the ballot of a recovery that has not ended. -/
theorem no_reported_at (g : GW) (ho : owners g) (hstg : stages g) (hrp : reported g)
    (dst : MachineRef) (hdst : is_Replica dst g) :
    ∀ (id src target : Nat) (b : tRecoverOK),
      g.log id = some { src := src, dst := target, ev := E.eRecoverOK b } →
      b.phase = tPhase.Committed →
      ∀ (i : tId) (bal : Int) (a : tRc),
        (g.machines dst).fields.Replica_rc.get { cid := i, bal := bal } = some a → a.stage ≠ 3 →
        ({ cid := b.cid, bal := b.abal } : tKey) ≠ { cid := i, bal := bal } := by
  intro id src target b hlog hph i bal a ha hne hk
  obtain ⟨hb, hl, hn⟩ := unended g ho hstg dst hdst _ a ha hne
  have h1 : b.cid = i := congrArg tKey.cid hk
  have h2 : b.abal = bal := congrArg tKey.bal hk
  have h0 : b.abal = 0 := (reported.reply_committed_fast_known hrp
    ⟨id, src, target, E.eRecoverOK b⟩ ⟨b, rfl⟩ ⟨dst⟩ hdst hlog hph
    (by show dst = leader b.cid b.abal; rw [h1, h2]; exact hl)
    (by show ¬ ({ cid := b.cid, bal := b.abal } : tKey) ∈ (g.machines dst).fields.Replica_ac
        rw [hk]; exact hn)).1
  have hb' : bal ≥ 1 := hb
  omega

/-- No recovery ended at line 71 on a command committed at the ballot of a recovery that has
not ended. -/
theorem no_witness_at (g : GW) (ho : owners g) (hstg : stages g) (hiv : invalidated g)
    (dst : MachineRef) (hdst : is_Replica dst g) :
    ∀ (l : MachineRef) (k' : tKey) (a' : tRc), is_Replica l g →
      (g.machines l).fields.Replica_rc.get k' = some a' → a'.out = 71 →
      ∀ (i : tId) (bal : Int) (a : tRc),
        (g.machines dst).fields.Replica_rc.get { cid := i, bal := bal } = some a → a.stage ≠ 3 →
        ({ cid := a'.wit.cid, bal := a'.wbal } : tKey) ≠ { cid := i, bal := bal } := by
  intro l k' a' hl ha' h71 i bal a ha hne hk
  obtain ⟨hb, hlead, hn⟩ := unended g ho hstg dst hdst _ a ha hne
  have h1 : a'.wit.cid = i := congrArg tKey.cid hk
  have h2 : a'.wbal = bal := congrArg tKey.bal hk
  have h0 : a'.wbal = 0 := (invalidated.out_71_fast_known hiv ⟨l⟩ hl ⟨dst⟩ hdst k' a' ha' h71
    (by show dst = leader a'.wit.cid a'.wbal; rw [h1, h2]; exact hlead)
    (by show ¬ ({ cid := a'.wit.cid, bal := a'.wbal } : tKey) ∈ (g.machines dst).fields.Replica_ac
        rw [hk]; exact hn)).1
  have hb' : bal ≥ 1 := hb
  omega

/-- No entry of a `ValidateOK` is for a command committed at the ballot of a recovery that
has not ended. -/
theorem no_entry_at (g : GW) (ho : owners g) (hstg : stages g) (hce : com_entries g)
    (dst : MachineRef) (hdst : is_Replica dst g) :
    ∀ (id src target : Nat) (b : tValidateOK) (y : tInv),
      g.log id = some { src := src, dst := target, ev := E.eValidateOK b } → y ∈ b.inv →
      y.com = true →
      ∀ (i : tId) (bal : Int) (a : tRc),
        (g.machines dst).fields.Replica_rc.get { cid := i, bal := bal } = some a → a.stage ≠ 3 →
        ({ cid := y.cid, bal := y.bal } : tKey) ≠ { cid := i, bal := bal } := by
  intro id src target b y hlog hy hc i bal a ha hne hk
  obtain ⟨hb, hlead, hn⟩ := unended g ho hstg dst hdst _ a ha hne
  have h1 : y.cid = i := congrArg tKey.cid hk
  have h2 : y.bal = bal := congrArg tKey.bal hk
  have h0 : y.bal = 0 := (com_entries.entry_com_fast_known hce ⟨id, src, target, E.eValidateOK b⟩
    ⟨b, rfl⟩ y ⟨dst⟩ hdst hlog hy hc (by show dst = leader y.cid y.bal; rw [h1, h2]; exact hlead)
    (by show ¬ ({ cid := y.cid, bal := y.bal } : tKey) ∈ (g.machines dst).fields.Replica_ac
        rw [hk]; exact hn)).1
  have hb' : bal ≥ 1 := hb
  omega

/-! ## The entries line 86 computes

What `invalidators` returns at a replica `x`, for a command `i` validated with the payload
`c` and the dependencies `d`, in the terms of the lemmas `entries` and `com_entries`. The
steps that send a `ValidateOK` take these in place of `set_facts`, `inits` and `committed`. -/

/-- An entry is of another command, outside `d`; one that is not committed is of a command
whose initial payload conflicts with `c` and whose initial dependencies do not have `i`. -/
theorem entries_key (g : GW) (hsf : set_facts g) (hin : inits g) (x : MachineRef)
    (hx : is_Replica x g) (i : tId) (c : Int) (d : PSet tId) (y : tInv)
    (hy : y ∈ invalidators (g.machines x).fields.Replica_st i c d) :
    y.cid ≠ i ∧ ¬ y.cid ∈ d ∧
    (y.com = false → y.cid.rep ∈ replicas ∧
      (∀ (lx : MachineRef), is_Replica lx g → lx = y.cid.rep →
        y.cid ∈ (g.machines lx).fields.Replica_pa) ∧
      (∀ (lx : MachineRef) (fx : tPa), is_Replica lx g →
        (g.machines lx).fields.Replica_pa.get y.cid = some fx →
        conflicts c fx.cmd = true ∧ ¬ i ∈ fx.deps)) := by
  obtain ⟨r, hr⟩ := get_of_mem (set_facts.invalidators_known hsf _ i c d y hy)
  obtain ⟨h1, h2, -, -, h5⟩ := set_facts.invalidators_sound hsf _ i c d y r hy hr
  refine ⟨h1, h2, fun hc => ?_⟩
  obtain ⟨-, h6, h7, h8⟩ := h5 hc
  refine ⟨inits.init_rep hin ⟨x⟩ hx y.cid r hr h6,
    fun lx hlx he => inits.init_sub hin ⟨x⟩ hx ⟨lx⟩ hlx y.cid r hr h6 he, fun lx fx hlx hfx => ?_⟩
  have hv := inits.init_value hin ⟨x⟩ hx ⟨lx⟩ hlx y.cid r fx hr h6 hfx
  have hd := inits.init_deps hin ⟨x⟩ hx ⟨lx⟩ hlx y.cid r fx hr h6 hfx
  exact ⟨by rw [← hv]; exact h8, fun h => h7 ((hd i).trans h)⟩

/-- An entry for a committed command: the command was committed, at the entry's ballot, with
a payload other than `Nop` that conflicts with `c`, and with dependencies that do not have
`i`. -/
theorem com_entries_key (g : GW) (hsf : set_facts g) (hcd : committed g) (x : MachineRef)
    (hx : is_Replica x g) (i : tId) (c : Int) (d : PSet tId) (y : tInv)
    (hy : y ∈ invalidators (g.machines x).fields.Replica_st i c d) (hc : y.com = true) :
    leader y.cid y.bal ∈ replicas ∧
    (∀ (ly : MachineRef) (dd : tAc), is_Replica ly g →
      (g.machines ly).fields.Replica_ac.get { cid := y.cid, bal := y.bal } = some dd →
      dd.done = true ∧ dd.cmd ≠ 1 ∧ ¬ i ∈ dd.deps ∧ conflicts c dd.cmd = true) ∧
    (∀ (ly : MachineRef), is_Replica ly g → ly = leader y.cid y.bal →
      ¬ ({ cid := y.cid, bal := y.bal } : tKey) ∈ (g.machines ly).fields.Replica_ac →
      y.bal = 0 ∧ y.cid ∈ (g.machines ly).fields.Replica_pa) ∧
    (∀ (ly : MachineRef) (fx : tPa), is_Replica ly g →
      ¬ ({ cid := y.cid, bal := y.bal } : tKey) ∈ (g.machines ly).fields.Replica_ac → y.bal = 0 →
      (g.machines ly).fields.Replica_pa.get y.cid = some fx →
      fx.fast = true ∧ ¬ i ∈ fx.deps ∧ conflicts c fx.cmd = true) := by
  obtain ⟨r, hr⟩ := get_of_mem (set_facts.invalidators_known hsf _ i c d y hy)
  obtain ⟨-, -, hb, h4, -⟩ := set_facts.invalidators_sound hsf _ i c d y r hy hr
  obtain ⟨hph, hn1, hni, hcf⟩ := h4 hc
  rw [hb]
  refine ⟨committed.committed_leader hcd ⟨x⟩ hx y.cid r hr hph, fun ly dd hly hdd => ?_,
    fun ly hly hl hn => committed.committed_fast_known hcd ⟨x⟩ hx ⟨ly⟩ hly y.cid r hr hph hl hn,
    fun ly fx hly hn h0 hfx => ?_⟩
  · have hv := committed.committed_slow hcd ⟨x⟩ hx ⟨ly⟩ hly y.cid r dd hr hph hdd
    have hvd := committed.committed_slow_deps hcd ⟨x⟩ hx ⟨ly⟩ hly y.cid r dd hr hph hdd
    exact ⟨hv.1, by rw [hv.2]; exact hn1, fun h => hni ((hvd i).symm.trans h),
      by rw [hv.2]; exact hcf⟩
  · have hv := committed.committed_fast hcd ⟨x⟩ hx ⟨ly⟩ hly y.cid r fx hr hph hn h0 hfx
    have hvd := committed.committed_fast_deps hcd ⟨x⟩ hx ⟨ly⟩ hly y.cid r fx hr hph hn h0 hfx
    exact ⟨hv.1, fun h => hni ((hvd i).symm.trans h), by rw [hv.2]; exact hcf⟩

/-! ## Obligations stated by hand

A lemma's obligations assume the lemma and every lemma it is proved `using`. Normalising all
of them for each goal of an obligation takes minutes, although most steps need none of the
others and the rest one or two of their invariants. So the obligations of the lemmas proved
`using` others are stated by hand, and each keeps what it needs.

`lemma_step T using P₁ … proves I₁ … at ev => tac` is the obligation of the lemma `T`
(proved `using P₁ …`, with invariants `I₁ …`) for a Replica's step on `ev`. `tac` runs with
the obligation's hypotheses introduced as `g i src dst pl hF hE hInv hnet hlog hi hst`, and
with the premise `hInv` taken apart as well: `hT : T g` and `h_Pⱼ : Pⱼ g`. `clear_premises`
removes `hInv` and the `h_Pⱼ`, once the step has taken what it needs of them.
`lemma_entry` is the same for a machine's entry, with `g m arg hF hE hInv`. `lemma_frame …
at ev₁ ev₂ …` is for the steps on which `T` carries over on its own.

These commands state theorems named like the obligations. Each file tags its theorems as
manual proofs (`attribute [pverifyProof] …`) in one command at its end. A tag written at a
theorem makes Lean wait for that theorem's proof before it reads on; without it the proofs
of a file start together, and the first part of each (its conditions, and their
normalisation) overlaps with the others. They still end one after the other, since a proof
that adds an auxiliary declaration waits for the theorems stated before it: a file takes
about the sum of its steps' times, and the steps of a lemma that are slow are spread over
several files. -/

open Lean Elab Tactic in
/-- Remove the premise `hInv` and its parts `h_<lemma>` from the goal. -/
elab "clear_premises" : tactic => liftMetaTactic fun g => g.withContext do
  let ds := (← getLCtx).foldl (init := #[]) fun acc d => acc.push d
  let mut g := g
  for d in ds.reverse do
    if !d.isImplementationDetail &&
        (d.userName == `hInv || d.userName.toString.startsWith "h_") then
      g ← g.clear d.fvarId
  return [g]

open Lean in
/-- The name an identifier stands for, without the marks a macro's quotation adds to it. -/
def plainName (i : Ident) : Name := i.getId.eraseMacroScopes

open Lean in
/-- `T g ∧ P₁ g ∧ …`, `PostInv "I₁" (I₁ g') ∧ …`, and the tactic that names the parts of
`hInv`. -/
def obligationParts (t : Ident) (ps invs : Array Ident) :
    MacroM (TSyntax `term × TSyntax `term × TSyntax `tactic) := do
  let all := (#[t] ++ ps).map fun p => mkIdent (plainName p)
  let invs := invs.map fun p => mkIdent (plainName p)
  let mut pre : TSyntax `term ← `($(all.back!) $(mkIdent `g))
  for p in all.pop.reverse do
    pre ← `($p $(mkIdent `g) ∧ $pre)
  let mut post : TSyntax `term ←
    `(PostInv $(Syntax.mkStrLit invs.back!.getId.toString) ($(invs.back!) $(mkIdent `g')))
  for iv in invs.pop.reverse do
    post ← `(PostInv $(Syntax.mkStrLit iv.getId.toString) ($iv $(mkIdent `g')) ∧ $post)
  let names : Array (TSyntax `term) :=
    #[⟨mkIdent `hT⟩] ++ ps.map fun p => ⟨mkIdent (Name.mkSimple ("h_" ++ (plainName p).toString))⟩
  let parts ← if ps.isEmpty then `(tactic| have $(mkIdent `hT) := $(mkIdent `hInv))
    else `(tactic| have ⟨$names,*⟩ := $(mkIdent `hInv))
  return (pre, post, parts)

open Lean in
set_option hygiene false in
scoped macro "lemma_step " t:ident " using " ps:ident* " proves " invs:ident* " at " ev:ident
    " => " tac:tacticSeq : command => do
  let n := plainName ev
  let (pre, post, parts) ← obligationParts t ps invs
  `(set_option maxHeartbeats 8000000 in
    theorem
        $(mkIdent (`Replica.Run ++ n.appendAfter ("_correct_" ++ (plainName t).toString))) :
      ∀ (g : GW) (i : Nat) (src dst : MachineRef) (pl : $(mkIdent (n.appendAfter "_payload"))),
        Framework g → g.error = none → $pre →
        g.net i = some { src := src, dst := dst, ev := $(mkIdent (`E ++ n)) pl } →
        g.log i = some { src := src, dst := dst, ev := $(mkIdent (`E ++ n)) pl } →
        i < g.clock → (g.machines dst).state = some S.Replica_Run →
        (g.machines dst).pending = none → (g.machines dst).waiting = none →
        (g.machines dst).halted = false →
        RunPost (fun g' ↦ $post) (GWorld.consume g i) dst (g.machines dst)
          ($(mkIdent (`Replica.Run ++ n.appendAfter "_handler")) pl) := by
      intro g i src dst pl hF hE hInv hnet hlog hi hst
      $parts:tactic
      ($tac))

open Lean in
set_option hygiene false in
scoped macro "lemma_entry " t:ident " using " ps:ident* " proves " invs:ident* " at " mach:ident
    " => " tac:tacticSeq : command => do
  let m := plainName mach
  let (pre, post, parts) ← obligationParts t ps invs
  `(set_option maxHeartbeats 8000000 in
    theorem
        $(mkIdent (m ++ `Run ++ Name.mkSimple ("entry_correct_" ++ (plainName t).toString))) :
      ∀ (g : GW) (m : MachineRef) (arg : G),
        Framework g → g.error = none → $pre →
        (g.machines m).state = some $(mkIdent (`S ++ m.appendAfter "_Run")) →
        (g.machines m).pending = some arg → (g.machines m).halted = false →
        RunPost (fun g' ↦ $post) g m { g.machines m with pending := none }
          ($(mkIdent (m ++ `Run ++ `entry)) arg) := by
      intro g m arg hF hE hInv
      $parts:tactic
      ($tac))

open Lean in
/-- The steps on which the lemma carries over on its own, and the two entries. -/
scoped macro "lemma_frame " t:ident " using " ps:ident* " proves " invs:ident* " at " evs:ident*
    : command => do
  let mut cmds : Array (TSyntax `command) := #[]
  for ev in evs do
    cmds := cmds.push (← `(lemma_step $t using $ps* proves $invs* at $ev =>
      clear_premises
      pverify_auto))
  for m in #[`Replica, `Env] do
    cmds := cmds.push (← `(lemma_entry $t using $ps* proves $invs* at $(mkIdent m) =>
      clear_premises
      pverify_auto))
  return ⟨mkNullNode cmds⟩

scoped macro "preaccepts_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step preaccepts using owners
      proves preaccept_rep preaccept_sub preaccept_value preaccept_deps
      at $ev => $tac)

scoped macro "preaccepts_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry preaccepts using owners
      proves preaccept_rep preaccept_sub preaccept_value preaccept_deps
      at $mach => $tac)

scoped macro "preaccepts_frame " evs:ident* : command =>
  `(lemma_frame preaccepts using owners
      proves preaccept_rep preaccept_sub preaccept_value preaccept_deps
      at $evs*)

scoped macro "validations_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step validations using candidates
      proves validate_rep validate_sub validate_value validate_deps
      at $ev => $tac)

scoped macro "validations_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry validations using candidates
      proves validate_rep validate_sub validate_value validate_deps
      at $mach => $tac)

scoped macro "validations_frame " evs:ident* : command =>
  `(lemma_frame validations using candidates
      proves validate_rep validate_sub validate_value validate_deps
      at $evs*)

scoped macro "inits_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step inits using config senders owners preaccepts validations candidates
      proves init_rep init_sub init_value init_deps
      at $ev => $tac)

scoped macro "inits_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry inits using config senders owners preaccepts validations candidates
      proves init_rep init_sub init_value init_deps
      at $mach => $tac)

scoped macro "inits_frame " evs:ident* : command =>
  `(lemma_frame inits using config senders owners preaccepts validations candidates
      proves init_rep init_sub init_value init_deps
      at $evs*)

scoped macro "prereplies_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step prereplies using records inits
      proves recok_pre_rep recok_pre_sub recok_pre_value recok_pre_deps
      at $ev => $tac)

scoped macro "prereplies_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry prereplies using records inits
      proves recok_pre_rep recok_pre_sub recok_pre_value recok_pre_deps
      at $mach => $tac)

scoped macro "prereplies_frame " evs:ident* : command =>
  `(lemma_frame prereplies using records inits
      proves recok_pre_rep recok_pre_sub recok_pre_value recok_pre_deps
      at $evs*)

scoped macro "candidates_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step candidates using records inits prereplies
      proves rc_cand_rep rc_cand_sub rc_cand rc_cand_deps
      at $ev => $tac)

scoped macro "candidates_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry candidates using records inits prereplies
      proves rc_cand_rep rc_cand_sub rc_cand rc_cand_deps
      at $mach => $tac)

scoped macro "candidates_frame " evs:ident* : command =>
  `(lemma_frame candidates using records inits prereplies
      proves rc_cand_rep rc_cand_sub rc_cand rc_cand_deps
      at $evs*)

scoped macro "values_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step values using records owners preaccepts validations candidates payloads kept
      proves rec_csub rec_cvalue ac_csub ac_cvalue
      at $ev => $tac)

scoped macro "values_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry values using records owners preaccepts validations candidates payloads kept
      proves rec_csub rec_cvalue ac_csub ac_cvalue
      at $mach => $tac)

scoped macro "values_frame " evs:ident* : command =>
  `(lemma_frame values using records owners preaccepts validations candidates payloads kept
      proves rec_csub rec_cvalue ac_csub ac_cvalue
      at $evs*)

scoped macro "payloads_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step payloads using records candidates values kept
      proves accept_csub accept_cvalue commit_csub commit_cvalue recok_csub recok_cvalue
      at $ev => $tac)

scoped macro "payloads_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry payloads using records candidates values kept
      proves accept_csub accept_cvalue commit_csub commit_cvalue recok_csub recok_cvalue
      at $mach => $tac)

scoped macro "payloads_frame " evs:ident* : command =>
  `(lemma_frame payloads using records candidates values kept
      proves accept_csub accept_cvalue commit_csub commit_cvalue recok_csub recok_cvalue
      at $evs*)

scoped macro "kept_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step kept using records values payloads
      proves rc_vsub rc_vvalue rc_lsub rc_lvalue
      at $ev => $tac)

scoped macro "kept_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry kept using records values payloads
      proves rc_vsub rc_vvalue rc_lsub rc_lvalue
      at $mach => $tac)

scoped macro "kept_frame " evs:ident* : command =>
  `(lemma_frame kept using records values payloads
      proves rc_vsub rc_vvalue rc_lsub rc_lvalue
      at $evs*)

scoped macro "voters_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step voters using records
      proves preok_known preok_recorded preok_deps preok_unique
      at $ev => $tac)

scoped macro "voters_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry voters using records
      proves preok_known preok_recorded preok_deps preok_unique
      at $mach => $tac)

scoped macro "voters_frame " evs:ident* : command =>
  `(lemma_frame voters using records
      proves preok_known preok_recorded preok_deps preok_unique
      at $evs*)

scoped macro "witnesses_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step witnesses using
      proves acks_replied ac_replied rc_replied rc_lfrom waits_sent inv_from pre_voted promise_pre
      at $ev => $tac)

scoped macro "witnesses_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry witnesses using
      proves acks_replied ac_replied rc_replied rc_lfrom waits_sent inv_from pre_voted promise_pre
      at $mach => $tac)

scoped macro "witnesses_frame " evs:ident* : command =>
  `(lemma_frame witnesses using
      proves acks_replied ac_replied rc_replied rc_lfrom waits_sent inv_from pre_voted promise_pre
      at $evs*)

scoped macro "ordering_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step ordering using config senders records preaccepts inits values voters
        conflict_facts set_facts owners
      proves preok_init preok_order
      at $ev => $tac)

scoped macro "ordering_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry ordering using config senders records preaccepts inits values voters
        conflict_facts set_facts owners
      proves preok_init preok_order
      at $mach => $tac)

scoped macro "ordering_frame " evs:ident* : command =>
  `(lemma_frame ordering using config senders records preaccepts inits values voters
        conflict_facts set_facts owners
      proves preok_init preok_order
      at $evs*)

scoped macro "phase1_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step phase1 using owners stages records inits voters
      proves pa_self eqs_acks acks_known acks_seen eqs_same udeps_sup pa_fast pa_done slow_value
        slow_deps
      at $ev => $tac)

scoped macro "phase1_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry phase1 using owners stages records inits voters
      proves pa_self eqs_acks acks_known acks_seen eqs_same udeps_sup pa_fast pa_done slow_value
        slow_deps
      at $mach => $tac)

scoped macro "phase1_frame " evs:ident* : command =>
  `(lemma_frame phase1 using owners stages records inits voters
      proves pa_self eqs_acks acks_known acks_seen eqs_same udeps_sup pa_fast pa_done slow_value
        slow_deps
      at $evs*)

scoped macro "votes_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step votes using config senders leaders owners stages records phase1
      proves accept_ballot accept_leader accept_sender accept_value accept_deps vote_known
        vote_recorded own_started own_known own_promised own_vote
      at $ev => $tac)

scoped macro "votes_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry votes using config senders leaders owners stages records phase1
      proves accept_ballot accept_leader accept_sender accept_value accept_deps vote_known
        vote_recorded own_started own_known own_promised own_vote
      at $mach => $tac)

scoped macro "votes_frame " evs:ident* : command =>
  `(lemma_frame votes using config senders leaders owners stages records phase1
      proves accept_ballot accept_leader accept_sender accept_value accept_deps vote_known
        vote_recorded own_started own_known own_promised own_vote
      at $evs*)

scoped macro "accepted_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step accepted using config senders leaders owners stages votes
      proves accepted_leader accepted_proposed accepted_value accepted_deps reply_accepted_leader
        reply_accepted_proposed reply_accepted_value reply_accepted_deps
      at $ev => $tac)

scoped macro "accepted_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry accepted using config senders leaders owners stages votes
      proves accepted_leader accepted_proposed accepted_value accepted_deps reply_accepted_leader
        reply_accepted_proposed reply_accepted_value reply_accepted_deps
      at $mach => $tac)

scoped macro "accepted_frame " evs:ident* : command =>
  `(lemma_frame accepted using config senders leaders owners stages votes
      proves accepted_leader accepted_proposed accepted_value accepted_deps reply_accepted_leader
        reply_accepted_proposed reply_accepted_value reply_accepted_deps
      at $evs*)

scoped macro "promises_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step promises using config senders records voters votes
      proves promise_known promise_recorded promise_unique promise_unique_dep promise_unique_init
        promise_voted promise_voted_deps vote_gap
      at $ev => $tac)

scoped macro "promises_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry promises using config senders records voters votes
      proves promise_known promise_recorded promise_unique promise_unique_dep promise_unique_init
        promise_voted promise_voted_deps vote_gap
      at $mach => $tac)

scoped macro "promises_frame " evs:ident* : command =>
  `(lemma_frame promises using config senders records voters votes
      proves promise_known promise_recorded promise_unique promise_unique_dep promise_unique_init
        promise_voted promise_voted_deps vote_gap
      at $evs*)

scoped macro "repliers_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step repliers using promises
      proves rc_acks_known rc_acks_promised rc_late_known rc_late_promised
      at $ev => $tac)

scoped macro "repliers_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry repliers using promises
      proves rc_acks_known rc_acks_promised rc_late_known rc_late_promised
      at $mach => $tac)

scoped macro "repliers_frame " evs:ident* : command =>
  `(lemma_frame repliers using promises
      proves rc_acks_known rc_acks_promised rc_late_known rc_late_promised
      at $evs*)

scoped macro "recovery_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step recovery using config senders records promises repliers
      proves rc_self rc_bmax rc_flags rc_top rc_vfrom rc_v rc_v_deps rc_lead rc_led rc_pre_acks
        rc_pany rc_pre rc_pre_deps rc_not_pre rc_l rc_l_deps rc_llead
      at $ev => $tac)

scoped macro "recovery_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry recovery using config senders records promises repliers
      proves rc_self rc_bmax rc_flags rc_top rc_vfrom rc_v rc_v_deps rc_lead rc_led rc_pre_acks
        rc_pany rc_pre rc_pre_deps rc_not_pre rc_l rc_l_deps rc_llead
      at $mach => $tac)

scoped macro "recovery_frame " evs:ident* : command =>
  `(lemma_frame recovery using config senders records promises repliers
      proves rc_self rc_bmax rc_flags rc_top rc_vfrom rc_v rc_v_deps rc_lead rc_led rc_pre_acks
        rc_pany rc_pre rc_pre_deps rc_not_pre rc_l rc_l_deps rc_llead
      at $evs*)

scoped macro "decisions_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step decisions using config leaders owners stages records inits votes accepted
      proves commit_leader commit_slow commit_slow_deps commit_fast_known commit_fast
        commit_fast_deps
      at $ev => $tac)

scoped macro "decisions_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry decisions using config leaders owners stages records inits votes accepted
      proves commit_leader commit_slow commit_slow_deps commit_fast_known commit_fast
        commit_fast_deps
      at $mach => $tac)

scoped macro "decisions_frame " evs:ident* : command =>
  `(lemma_frame decisions using config leaders owners stages records inits votes accepted
      proves commit_leader commit_slow commit_slow_deps commit_fast_known commit_fast
        commit_fast_deps
      at $evs*)

scoped macro "committed_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step committed using config leaders owners stages records inits votes accepted
        decisions
      proves committed_leader committed_slow committed_slow_deps committed_fast_known
        committed_fast committed_fast_deps
      at $ev => $tac)

scoped macro "committed_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry committed using config leaders owners stages records inits votes accepted
        decisions
      proves committed_leader committed_slow committed_slow_deps committed_fast_known
        committed_fast committed_fast_deps
      at $mach => $tac)

scoped macro "committed_frame " evs:ident* : command =>
  `(lemma_frame committed using config leaders owners stages records inits votes accepted
        decisions
      proves committed_leader committed_slow committed_slow_deps committed_fast_known
        committed_fast committed_fast_deps
      at $evs*)

scoped macro "reported_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step reported using leaders owners stages committed
      proves reply_committed_leader reply_committed_slow reply_committed_slow_deps
        reply_committed_fast_known reply_committed_fast reply_committed_fast_deps
      at $ev => $tac)

scoped macro "reported_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry reported using leaders owners stages committed
      proves reply_committed_leader reply_committed_slow reply_committed_slow_deps
        reply_committed_fast_known reply_committed_fast reply_committed_fast_deps
      at $mach => $tac)

scoped macro "reported_frame " evs:ident* : command =>
  `(lemma_frame reported using leaders owners stages committed
      proves reply_committed_leader reply_committed_slow reply_committed_slow_deps
        reply_committed_fast_known reply_committed_fast reply_committed_fast_deps
      at $evs*)

scoped macro "evidence_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step evidence using owners
      proves rc_quorum rc_validating out_range out_val done_slow done_quorum
      at $ev => $tac)

scoped macro "evidence_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry evidence using owners
      proves rc_quorum rc_validating out_range out_val done_slow done_quorum
      at $mach => $tac)

scoped macro "evidence_frame " evs:ident* : command =>
  `(lemma_frame evidence using owners
      proves rc_quorum rc_validating out_range out_val done_slow done_quorum
      at $evs*)

scoped macro "outcomes_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step outcomes using owners stages
      proves out_54 out_54_deps out_55 out_55_deps out_56 out_80
      at $ev => $tac)

scoped macro "outcomes_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry outcomes using owners stages
      proves out_54 out_54_deps out_55 out_55_deps out_56 out_80
      at $mach => $tac)

scoped macro "outcomes_frame " evs:ident* : command =>
  `(lemma_frame outcomes using owners stages
      proves out_54 out_54_deps out_55 out_55_deps out_56 out_80
      at $evs*)

scoped macro "validated_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step validated using owners stages
      proves out_64 out_64_deps out_65 out_66 out_71 out_75
      at $ev => $tac)

scoped macro "validated_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry validated using owners stages
      proves out_64 out_64_deps out_65 out_66 out_71 out_75
      at $mach => $tac)

scoped macro "validated_frame " evs:ident* : command =>
  `(lemma_frame validated using owners stages
      proves out_64 out_64_deps out_65 out_66 out_71 out_75
      at $evs*)

scoped macro "belated_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step belated using owners stages
      proves out_77 out_77_deps out_78 out_78_deps out_79
      at $ev => $tac)

scoped macro "belated_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry belated using owners stages
      proves out_77 out_77_deps out_78 out_78_deps out_79
      at $mach => $tac)

scoped macro "belated_frame " evs:ident* : command =>
  `(lemma_frame belated using owners stages
      proves out_77 out_77_deps out_78 out_78_deps out_79
      at $evs*)

scoped macro "invalidated_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step invalidated using leaders owners stages committed
      proves out_71_leader out_71_slow out_71_slow_deps out_71_fast_known out_71_fast
        out_71_fast_deps
      at $ev => $tac)

scoped macro "invalidated_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry invalidated using leaders owners stages committed
      proves out_71_leader out_71_slow out_71_slow_deps out_71_fast_known out_71_fast
        out_71_fast_deps
      at $mach => $tac)

scoped macro "invalidated_frame " evs:ident* : command =>
  `(lemma_frame invalidated using leaders owners stages committed
      proves out_71_leader out_71_slow out_71_slow_deps out_71_fast_known out_71_fast
        out_71_fast_deps
      at $evs*)

scoped macro "waiting_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step waiting using config leaders owners evidence
      proves waiting_leader waiting_started waiting_validated waiting_stage waits_large
      at $ev => $tac)

scoped macro "waiting_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry waiting using config leaders owners evidence
      proves waiting_leader waiting_started waiting_validated waiting_stage waits_large
      at $mach => $tac)

scoped macro "waiting_frame " evs:ident* : command =>
  `(lemma_frame waiting using config leaders owners evidence
      proves waiting_leader waiting_started waiting_validated waiting_stage waits_large
      at $evs*)

scoped macro "entries_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step entries using inits validations candidates set_facts
      proves validateok_sub entry_ne entry_out entry_rep entry_sub entry_rival entry_rival_deps
      at $ev => $tac)

scoped macro "entries_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry entries using inits validations candidates set_facts
      proves validateok_sub entry_ne entry_out entry_rep entry_sub entry_rival entry_rival_deps
      at $mach => $tac)

scoped macro "entries_frame " evs:ident* : command =>
  `(lemma_frame entries using inits validations candidates set_facts
      proves validateok_sub entry_ne entry_out entry_rep entry_sub entry_rival entry_rival_deps
      at $evs*)

scoped macro "com_entries_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step com_entries using leaders owners stages validations candidates set_facts
        committed entries
      proves entry_com_leader entry_com_slow entry_com_slow_deps entry_com_conf
        entry_com_fast_known entry_com_fast entry_com_fast_deps entry_com_fconf
      at $ev => $tac)

scoped macro "com_entries_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry com_entries using leaders owners stages validations candidates set_facts
        committed entries
      proves entry_com_leader entry_com_slow entry_com_slow_deps entry_com_conf
        entry_com_fast_known entry_com_fast entry_com_fast_deps entry_com_fconf
      at $mach => $tac)

scoped macro "com_entries_frame " evs:ident* : command =>
  `(lemma_frame com_entries using leaders owners stages validations candidates set_facts
        committed entries
      proves entry_com_leader entry_com_slow entry_com_slow_deps entry_com_conf
        entry_com_fast_known entry_com_fast entry_com_fast_deps entry_com_fconf
      at $evs*)

scoped macro "fastpath_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step fastpath using records promises
      proves fast_own_known fast_own fast_reply
      at $ev => $tac)

scoped macro "fastpath_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry fastpath using records promises
      proves fast_own_known fast_own fast_reply
      at $mach => $tac)

scoped macro "fastpath_frame " evs:ident* : command =>
  `(lemma_frame fastpath using records promises
      proves fast_own_known fast_own fast_reply
      at $evs*)

scoped macro "safety_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step safety using config senders sizes leaders conflict_facts owners stages records
        inits prereplies candidates values voters ordering phase1 votes promises recovery
        decisions committed reported evidence outcomes validated belated invalidated waiting
        entries com_entries fastpath witnesses accepted
      proves decided_proposed fast_proposed agreement
      at $ev => $tac)

scoped macro "safety_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry safety using config senders sizes leaders conflict_facts owners stages records
        inits prereplies candidates values voters ordering phase1 votes promises recovery
        decisions committed reported evidence outcomes validated belated invalidated waiting
        entries com_entries fastpath witnesses accepted
      proves decided_proposed fast_proposed agreement
      at $mach => $tac)

scoped macro "safety_frame " evs:ident* : command =>
  `(lemma_frame safety using config senders sizes leaders conflict_facts owners stages records
        inits prereplies candidates values voters ordering phase1 votes promises recovery
        decisions committed reported evidence outcomes validated belated invalidated waiting
        entries com_entries fastpath witnesses accepted
      proves decided_proposed fast_proposed agreement
      at $evs*)

end EPaxos
