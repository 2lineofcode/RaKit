use super::DatabaseView;
use gpui::AppContext;

#[gpui::test]
fn postgres_setup_shows_examples_without_filling_the_credentials(cx: &mut gpui::TestAppContext) {
    use crate::prefs::Prefs;
    use rakit_core::{DataDir, settings::Settings};

    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    let view = cx.new(|cx| DatabaseView::new(&data, cx));
    let (_, cx) =
        cx.add_window_view(|window, cx| gpui_kit::base::Root::new(view.clone(), window, cx));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_wizard(window, cx);
            view.wizard().unwrap().select_driver(0);
            view.wizard_next(window, cx);
            let wizard = view.wizard().unwrap();
            let fields = &wizard.server;
            for input in [
                &wizard.name,
                &fields.host,
                &fields.port,
                &fields.database,
                &fields.username,
                &fields.password,
                &fields.url,
            ] {
                assert!(input.read(cx).value().is_empty());
                assert!(!input.read(cx).presentation().placeholder().is_empty());
            }
            assert!(
                fields
                    .ca
                    .read(cx)
                    .presentation()
                    .placeholder()
                    .contains("BEGIN CERTIFICATE")
            );
            assert!(wizard.server_target(cx).is_err());
            let example = fields.url.read(cx).presentation().placeholder().clone();
            fields
                .url
                .update(cx, |input, cx| input.set_value(example, window, cx));
            view.import_postgres_url(window, cx);
            let target = view.wizard().unwrap().server_target(cx).unwrap();
            assert_eq!(target.database, "shop");
            assert_eq!(target.port, 5432);
            assert!(target.tls);
        })
    });
}

#[gpui::test]
#[ignore = "needs a local PostgreSQL server with RAKIT_TEST_PG and RAKIT_TEST_PG_PASSWORD"]
async fn postgres_wizard_tests_reviews_and_saves_without_remembering(
    cx: &mut gpui::TestAppContext,
) {
    use crate::{database::wizard::Step, prefs::Prefs};
    use rakit_core::{DataDir, database, settings::Settings};

    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
    let ca_pem = std::env::var_os("RAKIT_TEST_PG_CA").map(|p| std::fs::read_to_string(p).unwrap());
    let target = database::postgres::Target {
        engine: Default::default(),
        host: "127.0.0.1".into(),
        port: std::env::var("RAKIT_TEST_PG").unwrap().parse().unwrap(),
        database: "postgres".into(),
        username: "postgres".into(),
        tls: ca_pem.is_some(),
        ca_pem,
    };
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    let view = cx.new(|cx| DatabaseView::new(&data, cx));
    let (_, cx) =
        cx.add_window_view(|window, cx| gpui_kit::base::Root::new(view.clone(), window, cx));
    cx.executor().allow_parking();
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_wizard(window, cx);
            view.wizard().unwrap().select_driver(0);
            view.wizard_next(window, cx);
            let fields = &mut view.wizard().unwrap().server;
            fields.populate(&target, window, cx);
            fields.remember = false;
            fields.password.update(cx, |input, cx| {
                input.set_value(std::env::var("RAKIT_TEST_PG_PASSWORD").unwrap(), window, cx)
            });
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| view.update(cx, |view, cx| view.test_wizard_postgres(cx)));
    cx.condition(&view, |view, _| !view.busy).await;
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            assert!(view.wizard().unwrap().tested);
            view.wizard_next(window, cx);
            assert_eq!(view.wizard().unwrap().step, Step::Review);
            view.wizard_go(Step::Setup, window, cx);
            assert!(view.wizard().unwrap().tested);
            view.wizard_next(window, cx);
            view.save_wizard_postgres(false, window, cx);
        })
    });
    cx.condition(&view, |view, _| !view.busy).await;
    let profiles = database::profiles(&data).unwrap();
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].postgres.as_ref().unwrap().port, target.port);
    assert!(!data.root().join("database-passwords.json").exists());
}
