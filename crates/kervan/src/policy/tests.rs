use serde_json::json;

use super::*;

#[test]
fn deny_because_is_a_403_with_the_reason() {
    let Halt::Api(error) = Halt::from(Deny::because("post.not_author")) else { panic!("an ApiError") };
    assert_eq!(error.status.as_u16(), 403);
    assert_eq!(error.code, "authorization.denied");
    assert_eq!(error.params["reason"], json!("post.not_author"));
}

#[test]
fn deny_hidden_is_a_404() {
    let Halt::Api(error) = Halt::from(Deny::hidden().note("for the log")) else { panic!("an ApiError") };
    assert_eq!((error.status.as_u16(), error.code), (404, "item.not_found"));
    assert!(error.params.is_empty(), "Kervan names the table later");
}

#[test]
fn with_param_marks_refusals_only() {
    let refused = with_param(Deny::because("x").into(), "id", 7);
    let Halt::Api(error) = refused else { panic!() };
    assert_eq!(error.params["id"], json!(7));
    let other = with_param(Halt::internal("boom"), "id", 7);
    assert!(matches!(other, Halt::Internal(_)));
}

#[test]
fn actor_is_typed() {
    let req = Request::test().with_actor(5_i64);
    assert_eq!(req.actor::<i64>(), Some(&5));
    assert_eq!(req.actor::<u8>(), None);
    assert!(Request::test().require_actor::<i64>().is_err());
}
