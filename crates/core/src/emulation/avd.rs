//! Writes the virtual device definition. Rewritten before every start so the absolute path the
//! engine requires always matches where the portable folder is now. User data is never touched.

use std::collections::BTreeMap;

use crate::config::{CameraMode, InstanceConfig};
use crate::hardware::VirtualHardware;
use crate::paths::PortableLayout;
use crate::runtime::SystemImage;

pub fn write_avd(
    layout: &PortableLayout,
    instance: &InstanceConfig,
    image: &SystemImage,
    hardware: &VirtualHardware,
) -> std::io::Result<()> {
    let avd_dir = layout.avd_dir(&instance.id);
    std::fs::create_dir_all(&avd_dir)?;

    let ini = format!(
        "avd.ini.encoding=UTF-8\r\npath={}\r\npath.rel=avd\\{}.avd\r\ntarget=android-{}\r\n",
        avd_dir.display(),
        instance.id,
        image.api_level
    );
    std::fs::write(layout.avd_ini(&instance.id), ini)?;
    std::fs::write(avd_dir.join("config.ini"), build_config(instance, image, hardware))
}

/// The contents of config.ini, keys in ordinal order.
pub fn build_config(instance: &InstanceConfig, image: &SystemImage, hardware: &VirtualHardware) -> String {
    let yes_no = |value: bool| if value { "yes" } else { "no" }.to_string();
    let camera = match instance.camera {
        CameraMode::Webcam => "webcam0",
        CameraMode::Emulated => "emulated",
        CameraMode::None => "none",
    };
    let front = if instance.camera == CameraMode::Emulated { "emulated" } else { "none" };
    let display_name: String = instance.name.chars().filter(|&c| (' '..'\u{7f}').contains(&c) && c != '=').collect();

    let values: BTreeMap<&str, String> = [
        ("AvdId", instance.id.clone()),
        ("PlayStore.enabled", image.has_play_store().to_string()),
        ("abi.type", image.abi.clone()),
        ("avd.ini.displayname", display_name),
        ("avd.ini.encoding", "UTF-8".into()),
        ("disk.dataPartition.size", format!("{}G", instance.storage_gb.clamp(4, 256))),
        ("fastboot.forceColdBoot", yes_no(instance.cold_boot)),
        ("hw.accelerometer", "yes".into()),
        ("hw.audioInput", yes_no(instance.microphone)),
        ("hw.audioOutput", yes_no(instance.audio)),
        ("hw.battery", "yes".into()),
        ("hw.camera.back", camera.into()),
        ("hw.camera.front", front.into()),
        ("hw.cpu.arch", "x86_64".into()),
        ("hw.cpu.ncore", hardware.cpu_cores.to_string()),
        ("hw.gps", "yes".into()),
        ("hw.gpu.enabled", "yes".into()),
        ("hw.keyboard", "yes".into()),
        ("hw.lcd.density", hardware.density.to_string()),
        ("hw.lcd.height", hardware.height.to_string()),
        ("hw.lcd.width", hardware.width.to_string()),
        ("hw.mainKeys", "no".into()),
        ("hw.ramSize", hardware.ram_mb.to_string()),
        ("hw.sdCard", "no".into()),
        ("hw.sensors.orientation", "yes".into()),
        ("image.sysdir.1", image.sys_dir()),
        ("showDeviceFrame", "no".into()),
        ("tag.display", image.flavor().to_string()),
        ("tag.id", image.tag.clone()),
        ("vm.heapSize", if hardware.ram_mb >= 4096 { "512" } else { "256" }.into()),
    ]
    .into_iter()
    .collect();

    values.iter().map(|(key, value)| format!("{key}={value}\r\n")).collect()
}
