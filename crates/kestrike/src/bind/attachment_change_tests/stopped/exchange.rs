use super::*;

const PAIR: [Holds; 2] = [ENI_ALONE, ENI_ALONE];

fn placed(device: Device, at: &'static str) -> Layout {
    vec![
        (device, Some(at)),
        (Device::Root, Some(ROOT_AT)),
        (Device::Primary, Some(PRIMARY_AT)),
    ]
}

fn first_bound() -> Host {
    let mut host = Host::new(PAIR, &placed(Device::EniOf(false), X), BOOT, false);
    host.names = [false, false];
    let (line, status, _) = host.act(Act::Bind(false));
    assert_eq!(status, 0, "premise: the first interface binds: {line}");
    host
}

fn second_at_the_address_of_the_first() -> Host {
    let mut host = first_bound();
    strip_eni(&host.world.fixture, ENI_NETDEV, X);
    fs::remove_file(host.world.group_node(X)).unwrap();
    let group = format!("class/vfio/noiommu-{}", group_of(X));
    fs::remove_dir_all(host.world.fixture.host.sys.join(group)).unwrap();
    host.place(Device::EniOf(true), X);
    let (line, status, _) = host.act(Act::Bind(true));
    assert_eq!(status, 0, "premise: the second interface binds: {line}");
    assert_eq!(host.world.driver(X).as_deref(), Some("vfio-pci"), "premise");
    host
}

fn client_goes_on(host: &Host, b: bool) -> bool {
    let record = host.record(b).unwrap();
    crate::native::claims_interface(&host.world.fixture.host, &record)
}

#[test]
fn a_release_writes_nothing_to_another_interface_that_took_the_recorded_address() {
    let own = first_bound();
    let (line, status, _) = own.act(Act::Release(false));
    assert_eq!(status, 0, "control: his own interface goes back: {line}");
    assert_eq!(own.world.driver(X).as_deref(), Some("ena"), "control");
    let host = second_at_the_address_of_the_first();
    let (line, status, writes) = host.act(Act::Release(false));
    assert_eq!(
        (host.world.driver(X).as_deref(), writes.as_slice()),
        (Some("vfio-pci"), [].as_slice()),
        "the release of the first interface's record answered {line} {status}, and the second owner is \
         bound: {}",
        host.bound(true)
    );
}

#[test]
fn a_client_s_start_gives_its_environment_no_other_interface_that_took_the_recorded_address() {
    assert!(
        client_goes_on(&first_bound(), false),
        "control: his own interface"
    );
    let host = second_at_the_address_of_the_first();
    assert!(
        client_goes_on(&host, true),
        "control: the second client over its own"
    );
    let given = crate::native::allowed_devices(&host.record(false).unwrap());
    assert!(
        !client_goes_on(&host, false),
        "the first client's start passes its claim and gives its environment {given:?}, where the second \
         client's interface stands"
    );
}

fn inspected(host: &Host) -> String {
    use super::super::super::record_reads::{Asked, Sysfs, record_reads};
    let asked = Asked::new(host.world.dir(Owner::A), V1, X, None).unwrap();
    let mut out = Vec::new();
    let read = |read: Sysfs<'_>| match read {
        Sysfs::Link(path) => fs::read_link(path).map(|to| to.to_str().unwrap().to_owned()),
        Sysfs::Text(path) => fs::read_to_string(path),
    };
    record_reads(&host.world.fixture.host, &asked, read, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn the_inspector_s_read_tells_another_function_at_the_address_from_the_one_the_bind_moved() {
    let sets = [EBS, NONE];
    let mut host = Host::new(sets, &placed(Device::DiskOf(false), X), BOOT, false);
    host.names = [false, false];
    let (line, status, _) = host.act(Act::Bind(false));
    assert_eq!(status, 0, "premise: {line}");
    let own = inspected(&host);
    assert_eq!(own.lines().count(), 4, "control: {own}");
    host.world.leave(X);
    host.place(Device::Stranger(false), X);
    let kernel = FakeKernel::new(&host.world.fixture.host);
    let sys = &host.world.fixture.host;
    for (path, value) in [
        (sys.pci(X).join("driver_override"), "vfio-pci"),
        (sys.unbind_file("nvme"), X),
        (sys.bind_file("vfio-pci"), X),
    ] {
        super::super::super::host::Kernel::write(&kernel, &path, value).unwrap();
    }
    let other = inspected(&host);
    assert_ne!(
        own, other,
        "another volume's function on vfio-pci reads as the bound one:\n{other}"
    );
}

fn killed_behind_its_second_write(host: &Host, b: bool, kernel: &'static str) {
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        host.act_with(Act::Release(b), |binder| {
            let write = leaked(format!("{X}/driver_override={kernel}"));
            let die: Box<dyn FnOnce()> = Box::new(|| std::panic::panic_any("killed"));
            binder.kernel.after_write.replace(Some((write, die)));
        })
    }));
    assert!(ended.is_err(), "premise: the release is killed");
    assert_eq!(host.world.driver(X), None, "premise: on no driver");
}

#[test]
fn a_release_goes_on_behind_a_killed_one_beside_an_earlier_record_of_an_interface_that_is_away() {
    let first = first_bound();
    let records = [first.world.records()[0].clone(), None];
    for beside in [false, true] {
        let mut host = Walk {
            sets: PAIR,
            records: if beside {
                records.clone()
            } else {
                [None, None]
            },
            layout: placed(Device::EniOf(true), X),
            replaced: false,
            boot: LATER_BOOT,
        }
        .host();
        host.names = [true, true];
        let (line, status, _) = host.act(Act::Bind(true));
        assert_eq!(status, 0, "premise: the second interface binds: {line}");
        killed_behind_its_second_write(&host, true, "ena");
        let (line, status, _) = host.act(Act::Release(true));
        let (other, cleared, _) = host.act(Act::Release(false));
        assert!(
            status == 0,
            "an earlier record beside it: {beside}: the release answers {line} {status}, and the release \
             of the earlier record answers {other} {cleared}"
        );
    }
}
