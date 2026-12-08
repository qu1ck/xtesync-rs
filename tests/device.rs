//! Crosspoint device file manipulation against the mock device server.

use std::path::PathBuf;

use tempfile::TempDir;

use xtesync::device::DeviceClient;
use xtesync::mock::start_mock_device;

/// Mock device with a virtual SD card containing `/Books` and the credential stores.
async fn mock_device() -> (TempDir, DeviceClient) {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().to_path_buf();
    std::fs::create_dir_all(root.join("Books")).expect("Books");
    std::fs::create_dir_all(root.join("System Volume Information")).expect("SVI");
    std::fs::create_dir_all(root.join("XTCache")).expect("XTCache");
    std::fs::create_dir_all(root.join(".crosspoint")).expect(".crosspoint");
    std::fs::write(root.join(".crosspoint/wifi.json"), b"{\"ssid\":\"x\"}").expect("wifi.json");
    std::fs::write(root.join("Books/Existing.epub"), b"PKexisting book bytes").expect("Existing");
    std::fs::write(root.join("Books/notes.txt"), b"plain text").expect("notes");
    let dev = start_mock_device(
        root,
        "mockx4",
        false,
        xtesync::mock::mock_bind(),
        xtesync::mock::mock_bind(),
        81,
    )
    .await
    .expect("mock device");
    let client = DeviceClient::new(&dev.http_addr.to_string()).expect("client");
    (tmp, client)
}

fn write_local(tmp: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let path = tmp.path().join(name);
    std::fs::write(&path, bytes).expect("write local");
    path
}

#[tokio::test]
async fn status_reports_firmware_and_model() {
    let (_tmp, client) = mock_device().await;
    let status = client.status().await.expect("status");
    assert_eq!(status.device, "X4");
    assert_eq!(status.firmware_family, "crosspoint");
    assert_eq!(status.mode, "STA");
    assert_eq!(status.rssi, -50);
    assert_eq!(status.version, "2.0.0");
}

#[tokio::test]
async fn lists_folder_contents_and_flags_epubs() {
    let (_tmp, client) = mock_device().await;
    let files = client.list("/Books").await.expect("list");
    let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Existing.epub", "notes.txt"]);
    assert!(files[0].is_epub, "Existing.epub flagged as epub");
    assert!(!files[1].is_epub);
}

#[tokio::test]
async fn root_list_hides_protected_and_hidden_items() {
    let (_tmp, client) = mock_device().await;
    let files = client.list("/").await.expect("list root");
    let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
    assert!(!names.contains(&"System Volume Information"), "SVI hidden");
    assert!(!names.contains(&"XTCache"), "XTCache hidden");
    assert!(!names.contains(&".crosspoint"), "dotfiles hidden");
    assert!(names.contains(&"Books"), "Books visible");
}

#[tokio::test]
async fn upload_list_download_delete_round_trip() {
    let tmp = TempDir::new().expect("tempdir");
    let local = write_local(&tmp, "NewBook.epub", b"PKnew book bytes");
    let (_tmp, client) = mock_device().await;
    let msg = client
        .upload(&local, "/Books", false)
        .await
        .expect("upload");
    assert!(
        msg.contains("File uploaded successfully: NewBook.epub"),
        "{msg}"
    );
    let files = client.list("/Books").await.expect("list");
    assert!(
        files.iter().any(|f| f.name == "NewBook.epub"),
        "uploaded file listed"
    );

    let out = TempDir::new().expect("out dir");
    let downloaded = client
        .download("/Books/NewBook.epub", out.path())
        .await
        .expect("download");
    assert_eq!(
        std::fs::read(&downloaded).expect("read"),
        b"PKnew book bytes"
    );

    client
        .delete(&["/Books/NewBook.epub".to_string()])
        .await
        .expect("delete");
    let files = client.list("/Books").await.expect("list after delete");
    assert!(
        !files.iter().any(|f| f.name == "NewBook.epub"),
        "file removed"
    );
}

#[tokio::test]
async fn upload_without_overwrite_refuses_an_existing_name() {
    let tmp = TempDir::new().expect("tempdir");
    let local = write_local(&tmp, "Existing.epub", b"PKnew bytes");
    let (_tmp, client) = mock_device().await;
    let err = client
        .upload(&local, "/Books", false)
        .await
        .expect_err("must refuse");
    assert!(
        err.to_string()
            .contains("File already exists: Existing.epub"),
        "{err}"
    );
}

#[tokio::test]
async fn overwrite_replaces_the_file() {
    let tmp = TempDir::new().expect("tempdir");
    let local = write_local(&tmp, "Existing.epub", b"PKreplaced bytes");
    let (_tmp, client) = mock_device().await;
    client
        .upload(&local, "/Books", true)
        .await
        .expect("overwrite upload");
    let out = TempDir::new().expect("out dir");
    let downloaded = client
        .download("/Books/Existing.epub", out.path())
        .await
        .expect("download");
    assert_eq!(
        std::fs::read(&downloaded).expect("read"),
        b"PKreplaced bytes"
    );
}

#[tokio::test]
async fn credential_store_cannot_be_downloaded_or_deleted() {
    let (_tmp, client) = mock_device().await;
    let out = TempDir::new().expect("out dir");
    let err = client
        .download("/.crosspoint/wifi.json", out.path())
        .await
        .expect_err("download must be blocked");
    assert!(err.to_string().contains("403"), "{err}");

    let err = client
        .delete(&["/.crosspoint/wifi.json".to_string()])
        .await
        .expect_err("delete must be blocked");
    assert!(err.to_string().contains("Cannot delete"), "{err}");
}

#[tokio::test]
async fn delete_rejects_non_empty_folders() {
    let (_tmp, client) = mock_device().await;
    let err = client
        .delete(&["/Books".to_string()])
        .await
        .expect_err("must refuse");
    assert!(err.to_string().contains("Folder is not empty"), "{err}");
}

#[tokio::test]
async fn mkdir_then_delete_empty_folder() {
    let (_tmp, client) = mock_device().await;
    client.mkdir("/Books", "Read").await.expect("mkdir");
    let files = client.list("/Books").await.expect("list");
    assert!(
        files.iter().any(|f| f.name == "Read" && f.is_directory),
        "folder created"
    );
    client
        .delete(&["/Books/Read".to_string()])
        .await
        .expect("delete empty folder");
    let files = client.list("/Books").await.expect("list after delete");
    assert!(!files.iter().any(|f| f.name == "Read"), "folder removed");
}

#[tokio::test]
async fn listing_a_missing_directory_is_an_error() {
    let (_tmp, client) = mock_device().await;
    let err = client.list("/Nope").await.expect_err("must fail");
    assert!(err.to_string().contains("Directory not found"), "{err}");
}

#[tokio::test]
async fn download_of_a_directory_path_is_refused() {
    let (_tmp, client) = mock_device().await;
    let out = TempDir::new().expect("out dir");
    let err = client
        .download("/Books/", out.path())
        .await
        .expect_err("directory download must fail");
    assert!(
        err.to_string().contains("cannot download directory"),
        "{err}"
    );
}

#[tokio::test]
async fn upload_sanitizes_reserved_characters_in_the_name() {
    let (tmp, client) = mock_device().await;
    let local = write_local(&tmp, "Book? Name*.epub", b"PK sanitized bytes");
    let msg = client.upload(&local, "/Books", true).await.expect("upload");
    assert!(msg.contains("Book- Name-.epub"), "{msg}");
    let files = client.list("/Books").await.expect("list");
    let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
    assert!(names.contains(&"Book- Name-.epub".to_string()), "{names:?}");
    assert!(
        tmp.path().join("Books/Book- Name-.epub").is_file(),
        "file landed under the sanitized name"
    );
}

#[tokio::test]
async fn reupload_of_a_sanitized_book_replaces_its_device_copy() {
    let (tmp, client) = mock_device().await;
    let local = write_local(&tmp, "Book?.epub", b"PK v1");
    client
        .upload(&local, "/Books", true)
        .await
        .expect("upload 1");
    std::fs::write(&local, b"PK v2").expect("rewrite");
    let msg = client
        .upload(&local, "/Books", true)
        .await
        .expect("upload 2");
    assert!(msg.contains("Book-.epub"), "{msg}");
    let files = client.list("/Books").await.expect("list");
    let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
    assert_eq!(
        names.iter().filter(|n| *n == "Book-.epub").count(),
        1,
        "the re-upload replaced its copy instead of duplicating: {names:?}"
    );
    assert!(
        !names.iter().any(|n| n.contains("(2)")),
        "no suffixed twin appeared: {names:?}"
    );
    assert_eq!(
        std::fs::read(tmp.path().join("Books/Book-.epub")).unwrap(),
        b"PK v2"
    );
}

#[tokio::test]
async fn mkdir_sanitizes_the_folder_name() {
    let (_tmp, client) = mock_device().await;
    let created = client.mkdir("/Books", "Sci?Fi").await.expect("mkdir");
    assert_eq!(created, "Sci-Fi");
    let files = client.list("/Books").await.expect("list");
    assert!(
        files.iter().any(|f| f.name == "Sci-Fi" && f.is_directory),
        "sanitized folder created"
    );
}
