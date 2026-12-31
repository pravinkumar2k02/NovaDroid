use super::{host, instance, instance_with};
use crate::config::PerformanceProfile;
use crate::hardware::{
    Architecture, HostInfo, MINIMUM_RAM_MB, VirtualizationState, describe_virtualization, max_cores, max_ram_mb,
    memory, plan, recommend, warnings,
};

fn with(change: impl FnOnce(&mut HostInfo)) -> HostInfo {
    let mut host = host();
    change(&mut host);
    host
}

fn gpu(name: &str) -> HostInfo {
    with(|h| h.gpus = vec![name.into()])
}

#[test]
fn small_machines_get_the_low_profile() {
    assert_eq!(recommend(&with(|h| h.total_ram_mb = 4096)), PerformanceProfile::Low);
    assert_eq!(recommend(&with(|h| h.logical_processors = 4)), PerformanceProfile::Low);
}

#[test]
fn only_strong_machines_with_a_discrete_gpu_get_high() {
    assert_eq!(recommend(&gpu("NVIDIA GeForce RTX 3060")), PerformanceProfile::High);
    assert_eq!(recommend(&gpu("Intel(R) Graphics")), PerformanceProfile::Balanced);
    assert_eq!(recommend(&with(|h| h.total_ram_mb = 8192)), PerformanceProfile::Balanced);
}

#[test]
fn auto_follows_the_recommendation() {
    let plan = plan(&instance(), &host());
    assert_eq!(plan.profile, PerformanceProfile::Balanced);
    assert_eq!((plan.cpu_cores, plan.ram_mb, plan.width, plan.height, plan.density), (4, 3072, 1280, 720, 160));
}

#[test]
fn explicit_profiles_ignore_the_recommendation() {
    let low = instance_with(|i| i.profile = PerformanceProfile::Low);
    let plan = plan(&low, &gpu("NVIDIA GeForce RTX 4090"));
    assert_eq!((plan.cpu_cores, plan.ram_mb, plan.width, plan.height), (2, 2048, 960, 540));
}

#[test]
fn every_profile_gives_a_landscape_tablet_screen() {
    for profile in [PerformanceProfile::Low, PerformanceProfile::Balanced, PerformanceProfile::High] {
        let plan = plan(&instance_with(|i| i.profile = profile), &host());
        assert!(plan.width > plan.height);
        // Android uses its tablet layout from 600dp on the short side.
        assert!(plan.height * 160 / plan.density >= 600);
    }
}

#[test]
fn overrides_are_clamped_to_what_the_pc_can_spare() {
    let greedy = plan(
        &instance_with(|i| {
            i.cpu_cores = Some(64);
            i.ram_mb = Some(999_999);
            i.width = Some(10);
            i.height = Some(99_999);
            i.density = Some(5);
        }),
        &host(),
    );
    assert_eq!(greedy.cpu_cores, 10); // two threads stay free for Windows
    assert_eq!(greedy.ram_mb, 8192); // never more than half of the memory
    assert_eq!((greedy.width, greedy.height, greedy.density), (320, 3840, 120));

    let tiny = plan(
        &instance_with(|i| {
            i.cpu_cores = Some(0);
            i.ram_mb = Some(100);
        }),
        &host(),
    );
    assert_eq!((tiny.cpu_cores, tiny.ram_mb), (1, MINIMUM_RAM_MB));
}

#[test]
fn threads_are_left_for_windows() {
    for (threads, expected) in [(1, 1), (2, 1), (4, 2), (12, 10)] {
        assert_eq!(max_cores(&with(|h| h.logical_processors = threads)), expected);
    }
}

#[test]
fn memory_always_leaves_room_for_windows() {
    for (total, expected) in [(16384, 8192), (8192, 4096), (6144, 2048), (4096, 2048)] {
        assert_eq!(max_ram_mb(&with(|h| h.total_ram_mb = total)), expected);
    }
}

#[test]
fn warnings_explain_real_problems() {
    let hardware = plan(&instance(), &host());
    let one = |host: HostInfo, text: &str| {
        let found = warnings(&hardware, &host);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains(text), "{found:?}");
    };
    assert!(warnings(&hardware, &host()).is_empty());
    one(with(|h| h.on_battery = true), "battery");
    one(with(|h| h.available_ram_mb = 1500), "free right now");
    assert!(warnings(&hardware, &with(|h| h.total_ram_mb = 4096)).iter().any(|w| w.contains("4 GB of RAM")));
}

#[test]
fn integrated_and_discrete_gpus_are_told() {
    for (name, discrete) in [
        ("NVIDIA GeForce RTX 3060", true),
        ("AMD Radeon RX 6600", true),
        ("Intel(R) Arc(TM) A370M Graphics", true),
        ("Intel(R) Graphics", false),
        ("AMD Radeon(TM) Graphics", false),
    ] {
        assert_eq!(gpu(name).has_discrete_gpu(), discrete, "{name}");
    }
}

#[test]
fn only_x64_is_supported_by_the_engine() {
    assert!(host().is_engine_supported());
    assert!(!with(|h| h.architecture = Architecture::Arm64).is_engine_supported());
}

#[test]
fn every_virtualization_state_has_an_explanation() {
    use VirtualizationState::{Available, FeatureDisabled, HypervisorNotRunning, Unknown};
    for state in [Available, FeatureDisabled, HypervisorNotRunning, Unknown] {
        assert!(!describe_virtualization(state).trim().is_empty());
    }
    assert!(describe_virtualization(FeatureDisabled).contains("never changes Windows settings"));
}

#[test]
fn memory_is_read_from_windows() {
    let (total, available) = memory();
    assert!(total > 0);
    assert!((1..=total).contains(&available));
}
