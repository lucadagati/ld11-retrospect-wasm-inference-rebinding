//! E8: wire bytes of the device-tier messages, compared with the ESP32 codec (device/esp32-client/main/cbor.c).
use r2_core::proto::{Req, Resp};
fn hex(v: &impl serde::Serialize) -> String {
    let mut b = vec![];
    ciborium::into_writer(v, &mut b).unwrap();
    b.iter().map(|x| format!("{x:02x}")).collect()
}
#[test]
fn device_messages() {
    println!("CALL5 {}", hex(&Req::Call { app: "e8-mlp64".into(), req: 5 }));
    println!("CALL70000 {}", hex(&Req::Call { app: "e8-mlp64".into(), req: 70000 }));
    println!("OUT {}", hex(&Resp::CallOut { checksum: 3735928559, service_us: 812, nn_us: 640 }));
    println!("ERR {}", hex(&Resp::Err("not authorised".into())));
}
