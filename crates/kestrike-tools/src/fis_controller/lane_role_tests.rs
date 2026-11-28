use std::io;

use super::closed;
use crate::text::Text;

#[test]
fn a_failed_close_takes_the_place_of_the_reads_outcome() {
    let eio = || Err(io::Error::from_raw_os_error(5));
    let failed = Err(Text::from("[Errno 5] Input/output error"));
    assert_eq!(closed(Ok("{}"), eio()), failed);
    assert_eq!(
        closed::<&str>(Err(Text::from("the file is not UTF-8")), eio()),
        failed
    );
    assert_eq!(closed(Ok("{}"), Ok(())), Ok("{}"));
    assert_eq!(
        closed::<&str>(Err(Text::from("the file is not UTF-8")), Ok(())),
        Err(Text::from("the file is not UTF-8"))
    );
}
