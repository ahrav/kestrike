//! The owner's store over the table its configuration names, the one store two owner hosts read. The lab cfg
//! alone compiles the module, so a default build of the binary holds no code that opens a table.
//!
//! [`opened`] builds, from the settings [`settings`] gives, what the reconciler service builds for its own table: the AWS client over HTTPS with the
//! credentials of the host's role (`Role::instance`, the one credential source), the table by its
//! `DescribeTable` call (`Table::open`, which refuses a table keyed otherwise than by `pk` alone and one that
//! lists replicas), and the kernel crate's `Dynamo` over it. The client's configuration is the AWS crate's
//! DynamoDB class with one value of the owner's own: the deadline of one request is the configuration's
//! `store_request_deadline_us`, which the loader held at or below `store_deadline_us`, the deadline of one
//! store call that the owner's periods were accepted under (REQUEST-WITHIN-CALL of `kestrike::host::config`).
//! The class's own deadline of one second fits under no periods the loader accepts, and a request deadline
//! at or under the class's short deadline of 250 ms gives no class (`Service::within`), so the open
//! refuses a configuration that states one.
//!
//! What an open sends: `DescribeTable`, at most twice. The client crate sends the second request where the
//! first call ended before a complete reply, with a 5xx reply, or with a 4xx reply whose code it classes as
//! throttled (`Table::open`). Each call stands under one request's
//! deadline, which its credential fetch shares, so an open can take two of them. It writes nothing, takes no lock, and makes no store client
//! and no watermark. Behind it, one read or one write of the store is
//! one request under that deadline, and a group of them shares one deadline.

use kestrike::host::config::Config;
use kestrike::storage::store::dynamo::Dynamo;
use kestrike_aws::{ASK, Client, DYNAMODB, Https, Role, SystemClock, Table};

/// The store the process's own invocation opens.
pub(crate) type Store = Dynamo<Table<Https, SystemClock>>;

/// The store client's settings for `config`, with the table's name: the AWS crate's DynamoDB class in the
/// configuration's Region, within the deadline of one request that the configuration states in
/// microseconds (`Service::within`). That deadline stands above the class's short deadline of an asked
/// write (`kestrike_aws::ASK`), which a class of a shorter one would outlast. The call makes no client and
/// sends nothing, and [`opened`] builds from its value alone.
///
/// # Errors
///
/// As the text its caller prints to its operator, each behind the table's name: a request deadline at or
/// under the class's short deadline, zero among them, which names the request and that floor, read from
/// `kestrike_aws::ASK`; then a Region the AWS client's configuration refuses, which names the Region.
pub(crate) fn settings(config: &Config) -> Result<(kestrike_aws::Config, &str), String> {
    let (table, region) = (&config.table, &config.region);
    let request = config.store_request_deadline_us;
    let service = DYNAMODB.within(request).ok_or_else(|| {
        let floor = ASK.as_micros();
        format!(
            "the table {table}: the store client takes no request of {request} us, which stands at or \
             under its floor of {floor} us"
        )
    })?;
    let aws = kestrike_aws::Config::new(service, region);
    let aws =
        aws.ok_or_else(|| format!("the table {table}: the store client takes no Region {region}"))?;
    Ok((aws, table))
}

/// The store over the table `config` names in its Region, built from [`settings`].
///
/// # Errors
///
/// As the text its caller prints to its operator: the refusals of [`settings`], and the words of
/// `Table::open`'s refusal behind the table's name.
pub(crate) fn opened(config: &Config) -> Result<Store, String> {
    let ((aws, table), region) = (settings(config)?, &config.region);
    let client = Client::new(aws, Https::new(), Role::instance(), SystemClock);
    let opened = Table::open(client, table);
    opened
        .map(Dynamo)
        .map_err(|error| format!("the table {table} in {region}: {error}"))
}
