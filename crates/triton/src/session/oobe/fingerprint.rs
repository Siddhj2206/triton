use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FingerprintMsg {
    SelectFinger(usize),
    SimulateFingerTouch,
    RetryFingerprint,
}

pub(super) struct FingerprintState {
    pub(super) selected_finger: usize,
    pub(super) enroll: Enroll,
    pub(super) enroll_active: bool,
}

impl OobeApp {
    pub(super) fn update_fingerprint(&mut self, msg: FingerprintMsg) -> bool {
        match msg {
            FingerprintMsg::SelectFinger(idx) => {
                if idx < FINGERS.len() && self.fingerprint.selected_finger != idx {
                    self.fingerprint.selected_finger = idx;
                    self.error = None;
                    if !self.mock && self.fingerprint.enroll_active {
                        (self.dispatch)(OobeTask::StopFingerprint);
                    }
                    self.start_fingerprint();
                }
            }
            FingerprintMsg::SimulateFingerTouch => {
                if self.mock && !self.fingerprint.enroll.done {
                    let next =
                        (self.fingerprint.enroll.passed + 1).min(self.fingerprint.enroll.stages);
                    self.fingerprint.enroll.passed = next;
                    if next >= self.fingerprint.enroll.stages {
                        self.fingerprint.enroll.status = "enroll-completed".to_owned();
                        self.fingerprint.enroll.done = true;
                        self.fingerprint.enroll_active = false;
                    } else {
                        self.fingerprint.enroll.status = "enroll-stage-passed".to_owned();
                    }
                }
            }
            FingerprintMsg::RetryFingerprint => {
                self.error = None;
                self.start_fingerprint();
            }
        }
        false
    }
}
