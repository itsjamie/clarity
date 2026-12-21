//! Only fixed text crosses the desktop notification boundary.
pub(crate) const MESSAGE: &str = "New activity in Groups. Open Clarity to read it.";

#[cfg(target_os = "linux")]
pub(crate) async fn send() -> Result<Result<(), ashpd::Error>, tokio::time::error::Elapsed> {
    use ashpd::desktop::notification::{Notification, NotificationProxy};
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let proxy = NotificationProxy::new().await?;
        proxy
            .add_notification(
                "clarity-groups",
                Notification::new("Clarity Share").body(MESSAGE),
            )
            .await
    })
    .await
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires the private desktop in scripts/test-linux-notice.sh"]
async fn private_group_notice_reaches_desktop_portal() {
    assert_eq!(std::env::var("CLARITY_NOTICE_TEST").as_deref(), Ok("1"));
    send().await.unwrap().unwrap();
}
