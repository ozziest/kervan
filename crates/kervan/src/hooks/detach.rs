/// Every context type can make a copy for events: same data, but `db` is the plain pool
/// (never the request transaction).
pub trait Detach: Send + 'static {
    fn detach(&self) -> Self;
}
