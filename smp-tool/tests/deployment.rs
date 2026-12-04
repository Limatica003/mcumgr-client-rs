use core::time;
use serde::Deserialize;
use smp_tool::client::Client;
use std::{
    fs,
    net::SocketAddr,
    path::PathBuf,
    str::FromStr,
    time::{Duration, Instant},
};

mod common;

#[derive(Deserialize)]
struct Config {
    measurement_devices: Vec<Device>,
}

#[derive(Deserialize)]
struct Device {
    socket_addr: String,
}

#[tokio::test]
#[ignore] // run manually
async fn test_deployment() -> anyhow::Result<()> {
    let data = fs::read_to_string("../smp-tool/tests/devices.json")?;
    let config: Config = serde_json::from_str(&data)?;

    for dev in config.measurement_devices {
        let addr: SocketAddr = dev.socket_addr.parse()?;
        deploy(addr).await?;
    }

    Ok(())
}

async fn is_fw_loader_active(client: &mut Client) -> anyhow::Result<bool> {
    // Step 2 - Verify FW loader is running
    let image_state = client
        .get_img_state()
        .await
        .map_err(|e| anyhow::anyhow!(format!("get image state error: {e}")))?;

    Ok(image_state
        .images
        .iter()
        .any(|img| img.slot == 1 && img.active))
}

async fn deploy(addr: SocketAddr) -> anyhow::Result<()> {
    println!("Performing DFU on the endpoint: {}", addr);

    let bin_path = PathBuf::from_str("../smp-tool/tests/bin/zephyr.signed.bin").unwrap();
    let fw_hash_hex = "734d6cd4b530e864866f42c7f221de037be9056e4019221259a654154be104d5";

    common::wait_until_online(addr).await?;
    let mut client: Client = Client::new(addr, Some(time::Duration::from_millis(5000))).await?;

    // Step 1 - Check current hash
    let hash: String = common::get_hash(addr, 0).await?;
    if fw_hash_hex == hash {
        println!("Already running the target firmware!");
        if is_fw_loader_active(&mut client).await? {
            println!("Fw loader is active! switching to application");
            client.reset(None).await?;
            tokio::time::sleep(Duration::from_secs(1)).await;
            common::wait_until_online(addr).await?;
            if is_fw_loader_active(&mut client).await? {
                panic!("App could not be activated");
            }
        }
        return Ok(());
    }

    // Step 2 - Switch to FW Loader
    if !is_fw_loader_active(&mut client).await? {
        let res: Result<(), String> = client
            .reset(Some(1))
            .await
            .map_err(|e| format!("reset error: {e}"));

        if let Err(e) = res {
            panic!("reset step failed: {e}");
        }

        tokio::time::sleep(Duration::from_secs(1)).await; // wait after reboot
        common::wait_until_online(addr).await?;

        if !is_fw_loader_active(&mut client).await? {
            panic!("fw loader is not running");
        }
    }

    // Step 3 - Image upload
    // Upload with retry mechanism
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let res: std::result::Result<(), String> = client
            .flash(None, &bin_path, 256, false, fw_hash_hex)
            .await
            .map_err(|e| format!("flash error: {e}"));

        match res {
            Ok(()) => {
                println!("Uploading done!");
                break;
            }
            Err(e) => println!("{e}"),
        }

        if Instant::now() >= deadline {
            panic!("Upload failed");
            // or: return Err(anyhow::anyhow!("Upload failed"));
        }
    }

    // Step 4 - Switch back to app
    let res: Result<(), String> = client
        .reset(None)
        .await
        .map_err(|e| format!("reset error: {e}"));

    if let Err(e) = res {
        panic!("reset step failed: {e}");
    }

    tokio::time::sleep(Duration::from_secs(1)).await; // wait after reboot
    common::wait_until_online(addr).await?;

    if is_fw_loader_active(&mut client).await? {
        panic!("Application is not active");
    }

    Ok(())
}
