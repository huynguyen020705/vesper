//! Windows audio endpoint hot-unplug / hot-plug monitor using `wasapi::DeviceEventCallbacks`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::Sender;
use wasapi::{initialize_mta, DeviceEnumerator, DeviceEventCallbacks, DeviceState, Direction, Role};

/// Notification emitted when Windows audio endpoints change.
#[derive(Debug, Clone)]
pub enum DeviceNotification {
    Removed { device_id: String },
    StateChanged { device_id: String, active: bool },
    Added { device_id: String },
    DefaultChanged { device_id: String },
}

/// Background COM-MTA thread watching for USB DAC disconnect/reconnect events.
pub struct DeviceMonitor {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl DeviceMonitor {
    /// Starts monitoring Windows render endpoint notifications.
    pub fn start(tx: Sender<DeviceNotification>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let join = thread::Builder::new()
            .name("vesper-device-mon".to_owned())
            .spawn(move || {
                let _ = initialize_mta();
                let Ok(enumerator) = DeviceEnumerator::new() else {
                    return;
                };

                let mut callbacks = DeviceEventCallbacks::new();

                let tx_rem = tx.clone();
                callbacks.set_device_removed_callback(move |device_id: String| {
                    let _ = tx_rem.send(DeviceNotification::Removed { device_id });
                });

                let tx_state = tx.clone();
                callbacks.set_device_state_callback(
                    move |device_id: String, state: DeviceState| {
                        let _ = tx_state.send(DeviceNotification::StateChanged {
                            device_id,
                            active: state == DeviceState::Active,
                        });
                    },
                );

                let tx_add = tx.clone();
                callbacks.set_device_added_callback(move |device_id: String| {
                    let _ = tx_add.send(DeviceNotification::Added { device_id });
                });

                let tx_def = tx;
                callbacks.set_default_device_callback(
                    move |direction: Direction, role: Role, device_id: Option<String>| {
                        if direction == Direction::Render
                            && role == Role::Console
                            && let Some(id) = device_id
                        {
                            let _ = tx_def.send(DeviceNotification::DefaultChanged {
                                device_id: id,
                            });
                        }
                    },
                );

                let Ok(_registration) = enumerator.register_notification_callback(callbacks) else {
                    return;
                };

                while !stop_flag.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(120));
                }
            })
            .ok();

        Self { stop, join }
    }
}

impl Drop for DeviceMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}
