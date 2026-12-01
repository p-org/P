/-
Raft: the obligation of the lemma `extension` for a Leader's `eHeartbeatTimeout` step, by a frame
transfer (`Examples/Raft/Transfer.lean`).
-/
import Examples.Raft.Transfer

namespace Raft
open PLean Std.WP

-- A Leader sends an entry of its log: the solvers prove what the step changes (`HFrame`), and
-- `hb_transfer` carries the invariants over.
extension_step Leader.eHeartbeatTimeout =>
  have hT' := hT
  have hle := records.leader_elected h_records
  have heu := records.elected_unique h_records
  have hek := elogs.elog_keys h_elogs
  have hlow := elogs.elog_lower h_elogs
  have hnn := elogs.elog_nonneg h_elogs
  have hlf := logs.log_full h_logs
  have hlk := logs.log_keys h_logs
  clear_premises
  intro hpend hwait hhalt
  have hframe : RunPost (fun g' => HFrame g g' dst) (GWorld.consume g i) dst (g.machines dst)
      Server.Leader.eHeartbeatTimeout_handler := by
    clear hT hT' hle heu hek hlow hnn
    unfold HFrame NewAE
    pverify_auto
  exact RunPost.mono (fun g' h => hb_transfer g g' dst hst hT' hle heu hek hlow hnn h) hframe

extension_tag Leader.eHeartbeatTimeout

end Raft
