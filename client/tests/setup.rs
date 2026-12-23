//! The "Model" form of the set-up page (`desksteer::setup`): tables of inputs with the effects and the sentence each
//! must give. No window, no file, no keychain, no request: what the form asks for comes back as an effect.

use desksteer::engine::DEFAULT_ENDPOINT;
use desksteer::panel::words;
use desksteer::policy::Limits;
use desksteer::settings::{parse, HOSTED_ENDPOINT, HOSTED_MODEL};
use desksteer::setup::{Choice, Effect, Fill, Form, Input, Start, Typed};

/// An effect as a table writes it; "-" stands for no key, and a save with relaxed limits says so at its end.
fn show(effect: &Effect) -> String {
    let or_none = |key: &Option<String>| key.clone().unwrap_or_else(|| "-".to_string());
    match effect {
        Effect::Save { endpoint, model, limits, key } => format!("save({endpoint} {model} {}{})", or_none(key), if *limits == Limits::Relaxed { " relaxed" } else { "" }),
        Effect::Test { test, endpoint, model, key } => format!("test{test}({endpoint} {model} {})", or_none(key)),
        Effect::Forget { endpoint } => format!("forget({endpoint})"),
    }
}

/// One line of a table: what comes in, the effects it must give, and the sentence the form shows afterwards with
/// whether it says that something is wrong.
type Row = (Input, &'static str, &'static str, bool);

/// Run a table on a form; every line is checked.
fn play(name: &str, form: &mut Form, rows: Vec<Row>) {
    for (i, (input, effects, says, wrong)) in rows.into_iter().enumerate() {
        let what = format!("{name}, line {} ({input:?})", i + 1);
        let got: Vec<String> = form.step(input).iter().map(show).collect();
        assert_eq!(got.join(", "), effects, "{what}: effects");
        let view = form.view(false);
        assert_eq!((view.says.as_str(), view.wrong), (says, wrong), "{what}: what the form says");
    }
}

fn typed(endpoint: &str, model: &str, key: &str) -> Typed {
    Typed { endpoint: endpoint.to_string(), model: model.to_string(), key: key.to_string(), relaxed: false }
}

/// The same fields, with "Relaxed limits" ticked.
fn ticked(typed: Typed) -> Typed {
    Typed { relaxed: true, ..typed }
}

/// Nothing is set anywhere: no settings file, nothing in the environment.
fn nothing() -> Start {
    Start { file: Ok(None), endpoint: None, model: None, key: false, told: None }
}

/// A settings file with this text, and nothing in the environment.
fn file(text: &str) -> Start {
    Start { file: Ok(Some(parse(text).unwrap())), ..nothing() }
}

fn opened(start: Start) -> Form {
    let mut form = Form::new();
    form.step(Input::Open(start));
    form
}

fn fields(endpoint: &str, model: &str) -> Option<(String, String)> {
    Some((endpoint.to_string(), model.to_string()))
}

const OWN: &str = "http://127.0.0.1:8000/v1";

/// A first start: the hosted model is filled in, and saving it writes its address and name whatever the fields hold.
#[test]
fn a_first_start_offers_the_hosted_model() {
    let mut form = opened(nothing());
    assert_eq!(form.take_fill(), Some(Fill { fields: fields(HOSTED_ENDPOINT, HOSTED_MODEL), clear_key: true, relaxed: Some(false) }));
    assert_eq!(form.take_fill(), None, "a change to the fields is handed over once");
    assert_eq!((HOSTED_ENDPOINT, HOSTED_MODEL), ("https://api.desksteer.com/v1", "qwen/qwen4-35b-a3b"));
    let view = form.view(false);
    assert_eq!((view.choice, view.editable, view.key_editable, view.forget, view.testing), (Choice::Hosted, false, true, false, false));
    assert_eq!((view.key_placeholder, view.key_note.as_str()), (words::KEY_EMPTY_HOSTED, words::HOSTED_KEY_NOTE));
    assert_eq!((view.says.as_str(), view.wrong), (words::NOT_SAVED_YET, false));
    assert_eq!(view.key_note, "The hosted model needs a key: desksteer.com/hosted");
    // a key is kept for the address: the field says so, and it can be forgotten
    let view = form.view(true);
    assert_eq!((view.key_placeholder, view.forget), (words::KEY_STORED, true));

    play(
        "hosted",
        &mut form,
        vec![
            // the hosted model's address and name are not the person's to change; the key goes without the space around it
            (Input::Save(typed("http://elsewhere.example.test/v1", "another", " invented-key \n")), "save(https://api.desksteer.com/v1 qwen/qwen4-35b-a3b invented-key)", words::NOT_SAVED_YET, false),
            (Input::Saved(Ok(true)), "", words::SAVED_WITH_KEY, false),
            // an empty key field: the key that is kept stays as it is
            (Input::Save(typed(HOSTED_ENDPOINT, HOSTED_MODEL, "  ")), "save(https://api.desksteer.com/v1 qwen/qwen4-35b-a3b -)", words::SAVED_WITH_KEY, false),
            (Input::Saved(Ok(false)), "", words::SAVED, false),
            (Input::Saved(Err("it could not be written".into())), "", "it could not be written", true),
        ],
    );
    // after a save the fields show what was written, and the key is gone from the window
    form.step(Input::Saved(Ok(true)));
    assert_eq!(form.take_fill(), Some(Fill { fields: fields(HOSTED_ENDPOINT, HOSTED_MODEL), clear_key: true, relaxed: Some(false) }));
}

/// "My own endpoint": the fields are the person's, checked before anything is written or sent.
#[test]
fn my_own_endpoint() {
    let mut form = opened(nothing());
    form.take_fill();
    // from the hosted model, with nothing of the person's own to go back to: the fields stay, to be typed over
    form.step(Input::Choose(Choice::Own, typed(HOSTED_ENDPOINT, HOSTED_MODEL, "")));
    let view = form.view(false);
    assert_eq!((view.choice, view.editable, view.key_placeholder, view.key_note.as_str(), view.says.as_str()), (Choice::Own, true, words::KEY_EMPTY_OWN, "", ""));
    assert_eq!(form.take_fill(), None);
    // what is typed counts from the moment a field is left: the address is the one a key is kept for
    form.step(Input::Left(typed(" http://127.0.0.1:8000/v1/ ", "", "")));
    assert_eq!(form.endpoint(), "http://127.0.0.1:8000/v1/");

    play(
        "own",
        &mut form,
        vec![
            (Input::Save(typed(OWN, " ", "")), "", words::NO_MODEL_NAME, true),
            (Input::Save(typed("127.0.0.1:8000/v1", "m", "")), "", words::BAD_ADDRESS, true),
            (Input::Test(typed("ftp://127.0.0.1/v1", "m", "")), "", words::BAD_ADDRESS, true),
            (Input::Test(typed("", "m", "")), "", words::BAD_ADDRESS, true),
            (Input::Save(typed(" http://127.0.0.1:8000/v1 ", " my-model ", "")), "save(http://127.0.0.1:8000/v1 my-model -)", words::BAD_ADDRESS, true),
            (Input::Saved(Ok(false)), "", words::SAVED, false),
            // to the hosted model and back: what the person had typed is there again
            (Input::Choose(Choice::Hosted, typed(OWN, "my-model", "")), "", "", false),
        ],
    );
    assert_eq!(form.take_fill().and_then(|fill| fill.fields), fields(HOSTED_ENDPOINT, HOSTED_MODEL));
    assert_eq!((form.view(false).choice, form.view(false).editable, form.endpoint()), (Choice::Hosted, false, HOSTED_ENDPOINT));
    // choosing what is chosen already changes nothing
    form.step(Input::Choose(Choice::Hosted, typed("x", "y", "")));
    assert_eq!(form.take_fill(), None);
    form.step(Input::Choose(Choice::Own, typed(HOSTED_ENDPOINT, HOSTED_MODEL, "")));
    assert_eq!(form.take_fill(), Some(Fill { fields: fields(OWN, "my-model"), clear_key: false, relaxed: None }), "a key that was typed stays in its field, and the checkbox as it is");
    assert_eq!((form.view(false).choice, form.endpoint()), (Choice::Own, OWN));
}

/// What the form shows when it opens: the settings file's, else the environment's, and only without both the hosted
/// model.
#[test]
fn what_is_set_when_the_form_opens() {
    let shown = |start: Start| {
        let mut form = opened(start);
        let view = form.view(false);
        (view.choice, form.take_fill().and_then(|fill| fill.fields).unwrap(), view.says, view.wrong)
    };
    let own = |endpoint: &str, model: &str, says: &str, wrong: bool| (Choice::Own, (endpoint.to_string(), model.to_string()), says.to_string(), wrong);
    assert_eq!(shown(file(r#"{"endpoint": "http://127.0.0.1:9000/v1", "model": "m"}"#)), own("http://127.0.0.1:9000/v1", "m", "", false));
    // the hosted model, as a file names it (a slash at the end is the same address)
    let hosted = shown(file(r#"{"endpoint": "https://api.desksteer.com/v1/", "model": "qwen/qwen4-35b-a3b"}"#));
    assert_eq!((hosted.0, hosted.2.as_str()), (Choice::Hosted, ""));
    // the environment, without a file
    let env = Start { endpoint: Some("http://127.0.0.1:9000/v1".into()), model: Some("from-env".into()), ..nothing() };
    assert_eq!(shown(env.clone()), own("http://127.0.0.1:9000/v1", "from-env", words::NOT_SAVED_YET, false));
    // the file's values come before the environment's; what the file leaves out is the environment's, else the default
    let both = Start { file: file(r#"{"model": "from-file"}"#).file, ..env };
    assert_eq!(shown(both), own("http://127.0.0.1:9000/v1", "from-file", "", false));
    assert_eq!(shown(file(r#"{"model": "from-file"}"#)), own(DEFAULT_ENDPOINT, "from-file", "", false));
    assert_eq!(shown(Start { model: Some("from-env".into()), ..nothing() }), own(DEFAULT_ENDPOINT, "from-env", words::NOT_SAVED_YET, false));
    // a file that sets neither, and nothing in the environment: the hosted model is the offer
    assert_eq!(shown(file(r#"{"speed": "fast"}"#)).0, Choice::Hosted);
    // a file that cannot be used: the form says so and does not offer to replace it with the hosted model
    let broken = Start { file: Err("the file cannot be used".into()), ..nothing() };
    assert_eq!(shown(broken), own(DEFAULT_ENDPOINT, "", "the file cannot be used", true));
    // what the last task found wrong is said here as well
    let told = Start { told: Some("the key file is missing".into()), ..file(r#"{"endpoint": "http://127.0.0.1:9000/v1", "model": "m"}"#) };
    assert_eq!(shown(told), own("http://127.0.0.1:9000/v1", "m", "the key file is missing", true));
}

/// "Relaxed limits": off unless the settings file says otherwise, part of what Save writes, and the person's to
/// tick or clear like a field.
#[test]
fn the_switch_for_relaxed_limits() {
    let ticked_when = |start: Start| {
        let mut form = opened(start);
        (form.relaxed(), form.take_fill().and_then(|fill| fill.relaxed))
    };
    // a first start, a file without the member, a file that says "standard": not ticked
    assert_eq!(ticked_when(nothing()), (false, Some(false)));
    assert_eq!(ticked_when(file(r#"{"model": "m"}"#)), (false, Some(false)));
    assert_eq!(ticked_when(file(r#"{"model": "m", "limits": "standard"}"#)), (false, Some(false)));
    // a file that says "relaxed": ticked
    assert_eq!(ticked_when(file(r#"{"model": "m", "limits": "relaxed"}"#)), (true, Some(true)));
    // a file that cannot be used relaxes nothing
    assert_eq!(ticked_when(Start { file: Err("the file cannot be used".into()), ..nothing() }), (false, Some(false)));

    let mut form = opened(file(r#"{"endpoint": "http://127.0.0.1:8000/v1", "model": "m", "limits": "relaxed"}"#));
    form.take_fill();
    play(
        "limits",
        &mut form,
        vec![
            // Save writes what the checkbox shows at that moment
            (Input::Save(ticked(typed(OWN, "m", ""))), "save(http://127.0.0.1:8000/v1 m - relaxed)", "", false),
            (Input::Saved(Ok(false)), "", words::SAVED, false),
            (Input::Save(typed(OWN, "m", "")), "save(http://127.0.0.1:8000/v1 m -)", words::SAVED, false),
            (Input::Saved(Ok(false)), "", words::SAVED, false),
            // with a key, and for the hosted model as well
            (Input::Save(ticked(typed(OWN, "m", "invented-key"))), "save(http://127.0.0.1:8000/v1 m invented-key relaxed)", words::SAVED, false),
            (Input::Choose(Choice::Hosted, ticked(typed(OWN, "m", ""))), "", "", false),
            (Input::Save(ticked(typed(HOSTED_ENDPOINT, HOSTED_MODEL, ""))), "save(https://api.desksteer.com/v1 qwen/qwen4-35b-a3b - relaxed)", "", false),
            // nothing is written while the address is wrong, ticked or not
            (Input::Choose(Choice::Own, ticked(typed(HOSTED_ENDPOINT, HOSTED_MODEL, ""))), "", "", false),
            (Input::Save(ticked(typed("127.0.0.1", "m", ""))), "", words::BAD_ADDRESS, true),
            // a test sends nothing about the limits
            (Input::Test(ticked(typed(OWN, "m", ""))), "test1(http://127.0.0.1:8000/v1 m -)", words::TESTING, false),
        ],
    );
    // choosing a model changes the fields and leaves the checkbox to the person
    let mut form = opened(nothing());
    form.take_fill();
    form.step(Input::Choose(Choice::Own, ticked(typed(HOSTED_ENDPOINT, HOSTED_MODEL, ""))));
    form.step(Input::Choose(Choice::Hosted, ticked(typed(OWN, "m", ""))));
    assert_eq!(form.take_fill().map(|fill| fill.relaxed), Some(None));
    assert!(form.relaxed(), "what the person ticked is what the form has");
    // after a save the checkbox shows what was written
    form.step(Input::Save(ticked(typed(HOSTED_ENDPOINT, HOSTED_MODEL, ""))));
    form.step(Input::Saved(Ok(false)));
    assert_eq!(form.take_fill().and_then(|fill| fill.relaxed), Some(true));
    // the two sentences of the switch
    assert_eq!(words::RELAXED, "Relaxed limits (for testing)");
    assert_eq!(words::RELAXED_NOTE, "Tasks may start in any app, and Desksteer does not ask before a consequential click. Password fields are still typed by you. Use a separate macOS account.");
}

/// Where the key comes from: when the settings file says, the file's choice wins and the key field is not used.
#[test]
fn the_settings_file_says_where_the_key_comes_from() {
    let mut form = opened(file(r#"{"endpoint": "http://127.0.0.1:8000/v1", "model": "m", "api_key_file": "~/keys/invented"}"#));
    let view = form.view(true);
    assert_eq!((view.key_editable, view.key_placeholder, view.forget), (false, "", false), "a key in the keychain is not offered either");
    assert_eq!(view.key_note, "The key comes from the file that the settings file names: ~/keys/invented");
    play(
        "key file",
        &mut form,
        vec![
            // whatever is in the key field stays there
            (Input::Save(typed(OWN, "m", "invented-key")), "save(http://127.0.0.1:8000/v1 m -)", "", false),
            (Input::Test(typed(OWN, "m", "invented-key")), "test1(http://127.0.0.1:8000/v1 m -)", words::TESTING, false),
            (Input::Forget(typed(OWN, "m", "")), "", words::TESTING, false),
        ],
    );
    let form = opened(file(r#"{"model": "m", "api_key_env": "INVENTED_KEY"}"#));
    let view = form.view(false);
    assert_eq!((view.key_editable, view.key_note.as_str()), (false, "The key comes from the environment variable INVENTED_KEY, as the settings file says."));
    // DESKSTEER_API_KEY is set: a key can still be saved, and the form says which one is used
    for start in [Start { key: true, ..nothing() }, Start { key: true, ..file(r#"{"model": "m"}"#) }] {
        let form = opened(start);
        let view = form.view(false);
        assert_eq!((view.key_editable, view.key_note.as_str()), (true, words::KEY_FROM_ENVIRONMENT));
    }
    // neither: for my own endpoint there is nothing to say about the key
    let form = opened(file(r#"{"endpoint": "http://127.0.0.1:8000/v1", "model": "m"}"#));
    assert_eq!((form.view(false).key_editable, form.view(false).key_note.as_str(), form.view(false).key_placeholder), (true, "", words::KEY_EMPTY_OWN));
}

/// "Test" sends the values in the form, saved or not, and shows what came of the last test that was asked for.
#[test]
fn the_test_request() {
    let mut form = opened(nothing());
    form.step(Input::Choose(Choice::Own, typed("", "", "")));
    play(
        "test",
        &mut form,
        vec![
            (Input::Test(typed(OWN, "m", "invented-key")), "test1(http://127.0.0.1:8000/v1 m invented-key)", words::TESTING, false),
            (Input::Tested { test: 1, result: Ok(()) }, "", words::CONNECTED, false),
            // without a key in the field, the key a task would be sent with is the one to try
            (Input::Test(typed(OWN, "m", "")), "test2(http://127.0.0.1:8000/v1 m -)", words::TESTING, false),
            (Input::Test(typed(OWN, "other", "")), "test3(http://127.0.0.1:8000/v1 other -)", words::TESTING, false),
            // an answer to an earlier test says nothing about what the form shows now
            (Input::Tested { test: 2, result: Ok(()) }, "", words::TESTING, false),
            (Input::Tested { test: 3, result: Err(words::KEY_NOT_ACCEPTED.into()) }, "", words::KEY_NOT_ACCEPTED, true),
            (Input::Tested { test: 3, result: Ok(()) }, "", words::KEY_NOT_ACCEPTED, true),
        ],
    );
    assert_eq!(form.take_fill().map(|fill| fill.clear_key), Some(true), "only the opening touched the fields: a test leaves the key where it is");
    form.step(Input::Test(typed(OWN, "m", "")));
    assert!(form.view(false).testing);
    form.step(Input::Tested { test: 4, result: Ok(()) });
    assert!(!form.view(false).testing);
    // the form opens again while a test is on its way: its answer is not this form's
    form.step(Input::Test(typed(OWN, "m", "")));
    form.step(Input::Open(file(r#"{"endpoint": "http://127.0.0.1:8000/v1", "model": "m"}"#)));
    form.step(Input::Tested { test: 5, result: Ok(()) });
    assert_eq!((form.view(false).testing, form.view(false).says.as_str()), (false, ""));
}

/// "Forget key" is for the address in the form.
#[test]
fn forgetting_a_key() {
    let mut form = opened(file(r#"{"endpoint": "http://127.0.0.1:8000/v1", "model": "m"}"#));
    play(
        "forget",
        &mut form,
        vec![
            (Input::Forget(typed("http://127.0.0.1:9000/v1/", "m", "")), "forget(http://127.0.0.1:9000/v1/)", "", false),
            (Input::Forgot(Ok(())), "", words::KEY_FORGOTTEN, false),
            (Input::Forgot(Err("it could not be removed".into())), "", "it could not be removed", true),
        ],
    );
}
