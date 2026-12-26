use std::fs::{self, File};
use std::io;

use super::{Node, Target, Withheld, withheld};

const IMAGE: Node = Node::Regular {
    device: 66305,
    inode: 7,
};

#[test]
fn a_line_is_withheld_from_the_image_s_inode_from_a_block_device_and_from_a_file_beside_an_unread_image()
 {
    let beside = Node::Regular {
        device: 66305,
        inode: 8,
    };
    let elsewhere = Node::Regular {
        device: 66306,
        inode: 7,
    };
    let cases = [
        (Target::Node(IMAGE), IMAGE, Some(Withheld::Image)),
        (Target::Node(IMAGE), beside, None),
        (Target::Node(IMAGE), elsewhere, None),
        (Target::Node(IMAGE), Node::Other, None),
        (Target::Node(IMAGE), Node::Block, Some(Withheld::Block)),
        (
            Target::Node(Node::Block),
            Node::Block,
            Some(Withheld::Block),
        ),
        (Target::Node(Node::Block), IMAGE, None),
        (Target::Node(Node::Block), Node::Other, None),
        (Target::Node(Node::Other), IMAGE, None),
        (Target::Absent, IMAGE, None),
        (Target::Absent, Node::Other, None),
        (Target::Absent, Node::Block, Some(Withheld::Block)),
        (Target::Unread, IMAGE, Some(Withheld::Uncompared)),
        (Target::Unread, Node::Other, None),
        (Target::Unread, Node::Block, Some(Withheld::Block)),
    ];
    for (named, stream, verdict) in cases {
        assert_eq!(withheld(named, stream), verdict, "{named:?} {stream:?}");
    }
}

#[test]
fn a_failed_read_of_the_image_s_name_is_absent_only_for_a_name_that_names_no_file() {
    let absent = io::Error::from(io::ErrorKind::NotFound);
    assert_eq!(Target::of(Err(absent)), Target::Absent);
    for kind in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::NotADirectory,
        io::ErrorKind::Other,
    ] {
        assert_eq!(
            Target::of(Err(io::Error::from(kind))),
            Target::Unread,
            "{kind:?}"
        );
    }
}

#[test]
fn a_node_is_a_regular_file_by_device_and_inode_a_block_device_or_another_kind() {
    use std::os::unix::fs::MetadataExt;
    let dir = super::opened_tests::scratch("stream-node");
    let path = dir.join("file");
    fs::write(&path, b"abc").expect("a file");
    let meta = fs::metadata(&path).expect("its metadata");
    assert_eq!(
        Node::of(&meta),
        Node::Regular {
            device: meta.dev(),
            inode: meta.ino(),
        }
    );
    assert_eq!(
        Target::of(Ok(meta)),
        Target::Node(Node::of(&fs::metadata(&path).expect("again")))
    );
    assert_eq!(
        Node::of(&fs::metadata(&dir).expect("a directory")),
        Node::Other
    );
    let null = File::open("/dev/null").expect("the null device");
    assert_eq!(
        Node::of(&null.metadata().expect("its metadata")),
        Node::Other
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn each_withheld_stream_states_its_cause() {
    assert_eq!(Withheld::Image.to_string(), "is the image");
    assert_eq!(
        Withheld::Block.to_string(),
        "is a block device, which can share bytes with the image"
    );
    assert_eq!(
        Withheld::Uncompared.to_string(),
        "is a file that could not be compared with the image"
    );
}
