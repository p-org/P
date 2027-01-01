type tLockReq = (clientId: tClientId, lockId: tLockId, rId: int);
type tLockResp = (status: tLockRespStatus, clientId: tClientId, lockId: tLockId, lockStatus: tLockStatus, rId: int);
type tReleaseReq = (clientId: tClientId, lockId: tLockId, rId: int);
type tReleaseResp = (status: tReleaseRespStatus, clientId: tClientId, lockId: tLockId, lockStatus: tLockStatus, rId: int);
type tLockId = int;
type tClientId = int;

enum tLockStatus {
  LOCKED,
  FREE
}

enum tLockRespStatus {
  LOCK_SUCCESS,
  LOCK_ERROR
}

enum tReleaseRespStatus {
  RELEASE_SUCCESS,
  RELEASE_ERROR
}


// event: write lock request (client to lock server)
event eLockReq : tLockReq;
// event: write lock response (lock to client)
event eLockResp : tLockResp;
// event: write release request (client to lock server)
event eReleaseReq : tReleaseReq;
// event: write release response (lock to client)
event eReleaseResp : tReleaseResp;


spec CheckLockReleaseCorrectness observes eLockResp, eReleaseResp, eLockReq, eReleaseReq {
  // foreign function
  var lockClientPair: map[tLockId, tClientId];
  start state WaitForReqAndResp {
    on eLockResp do (resp: tLockResp) {
      // assert only see lock success if nobody acquired lock at that time
      if (resp.lockId in lockClientPair) {
        assert resp.status == LOCK_ERROR, f"Lock {resp.lockId} is already acquired, expects lock error but received lock success";
      }
      else {
        assert resp.status == LOCK_SUCCESS, f"Expect success lock lockId: {resp.lockId} in lock response, but received failed lock";
        lockClientPair.insertNew(resp.lockId, resp.clientId);
      }
    }
    // assert only see release success if the lock is being acquired by the client
     on eReleaseResp do (resp: tReleaseResp) {
      if (resp.lockId in lockClientPair) {
        if (resp.clientId == lockClientPair[resp.lockId]) {
            assert resp.status == RELEASE_SUCCESS, f"Expect success release locId: {resp.lockId} in release response, but received failed release. rId: {resp.rId}";
            lockClientPair.remove(resp.lockId);
        }
        else {
        assert resp.status == RELEASE_ERROR, f"Lock {resp.lockId} is being acquired by other clients in release request, should have returned release error. rId: {resp.rId}";
        }
      } else {
        assert resp.status == RELEASE_ERROR, f"Lock {resp.lockId} in the release request has not been acquired yet, should have returned release error. rId: {resp.rId}";
      }
    }
     on eLockReq do {}
     on eReleaseReq do {}
  }
}
