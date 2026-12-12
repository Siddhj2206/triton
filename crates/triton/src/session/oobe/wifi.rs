use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WifiMsg {
    SelectWifi(String),
    WifiPassKey(KeyPress),
    ConnectWifi,
    ScanWifi,
}

pub(super) struct WifiState {
    pub(super) network: Network,
    pub(super) selected_ssid: Option<String>,
    pub(super) wifi_password: TextInputState,
    pub(super) wifi_connecting: bool,
}

impl OobeApp {
    pub(super) fn update_wifi(&mut self, msg: WifiMsg) -> bool {
        let mut refocus = false;
        match msg {
            WifiMsg::SelectWifi(ssid) => {
                self.error = None;
                let ap = self
                    .wifi
                    .network
                    .access_points
                    .iter()
                    .find(|ap| ap.ssid == ssid)
                    .cloned();
                if let Some(ap) = ap {
                    if !ap.secure || ap.saved {
                        self.wifi.selected_ssid = Some(ssid.clone());
                        self.wifi.wifi_connecting = true;
                        (self.dispatch)(OobeTask::ConnectWifi {
                            ssid,
                            password: None,
                        });
                    } else {
                        self.wifi.selected_ssid = Some(ssid);
                        self.wifi.wifi_password = TextInputState::new("");
                        refocus = true;
                    }
                }
            }
            WifiMsg::WifiPassKey(press) => {
                if press.key == Key::Enter {
                    if let Some(ssid) = self.wifi.selected_ssid.clone()
                        && !self.wifi.wifi_password.value.is_empty()
                    {
                        self.wifi.wifi_connecting = true;
                        self.error = None;
                        (self.dispatch)(OobeTask::ConnectWifi {
                            ssid,
                            password: Some(Secret::new(self.wifi.wifi_password.value.clone())),
                        });
                    }
                } else {
                    self.wifi.wifi_password.apply_key(&press.to_event());
                }
            }
            WifiMsg::ConnectWifi => {
                if let Some(ssid) = self.wifi.selected_ssid.clone() {
                    self.wifi.wifi_connecting = true;
                    self.error = None;
                    let password = (!self.wifi.wifi_password.value.is_empty())
                        .then(|| Secret::new(self.wifi.wifi_password.value.clone()));
                    (self.dispatch)(OobeTask::ConnectWifi { ssid, password });
                }
            }
            WifiMsg::ScanWifi => {
                (self.dispatch)(OobeTask::ScanWifi);
            }
        }
        refocus
    }
}
