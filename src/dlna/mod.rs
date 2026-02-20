// src/dlna/mod.rs - DLNA/UPnP client for browsing media servers

use rupnp::ssdp::{SearchTarget, URN};
use rupnp::http::Uri;
use std::time::Duration;
use std::error::Error;
use futures_util::stream::StreamExt;
use tokio::runtime::Runtime;

#[derive(Debug, Clone)]
pub struct DlnaItem {
    pub id: String,
    pub title: String,
    pub is_container: bool,  // true for folders, false for files
    pub url: Option<String>, // Media URL for playable items
}

#[derive(Debug, Clone)]
pub struct DlnaServer {
    pub friendly_name: String,
    pub url: String,
    #[allow(dead_code)]
    pub device_type: String,
}

pub struct DlnaClient {
    runtime: Runtime,
    current_server: Option<DlnaServer>,
}

impl DlnaClient {
    pub fn new() -> Result<Self, Box<dyn Error>> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        Ok(DlnaClient {
            runtime,
            current_server: None,
        })
    }

    /// Discover DLNA/UPnP MediaServer devices on the network
    /// Equivalent to mpvDLNA.py list() function
    pub fn discover_servers(&self, timeout_secs: u64) -> Result<Vec<DlnaServer>, Box<dyn Error>> {
        self.runtime.block_on(async {
            println!("Searching for DLNA MediaServer devices (timeout: {}s)...", timeout_secs);

            // Search for ContentDirectory service (all DLNA servers must have this)
            let search_target = SearchTarget::URN(URN::service("schemas-upnp-org", "ContentDirectory", 1));
            let devices = rupnp::discover(&search_target, Duration::from_secs(timeout_secs), Some(10)).await?;
            tokio::pin!(devices);

            let mut servers = Vec::new();
            while let Some(device_result) = devices.next().await {
                match device_result {
                    Ok(device) => {
                        let device_type = device.device_type().to_string();

                        // Filter only MediaServer devices (equivalent to Python "MediaServer" in device.device_type)
                        if device_type.contains("MediaServer") {
                            let server = DlnaServer {
                                friendly_name: device.friendly_name().to_string(),
                                url: device.url().to_string(),
                                device_type,
                            };

                            println!("Found MediaServer: {} at {}", server.friendly_name, server.url);
                            servers.push(server);
                        }
                    }
                    Err(e) => {
                        eprintln!("Error discovering device: {}", e);
                    }
                }
            }

            if servers.is_empty() {
                println!("No DLNA MediaServer devices found on network.");
            } else {
                println!("Discovery complete. Found {} MediaServer(s).", servers.len());
            }

            Ok(servers)
        })
    }

    /// Connect to a specific DLNA server
    pub fn connect(&mut self, server: DlnaServer) -> Result<(), Box<dyn Error>> {
        println!("Connecting to DLNA server: {} ({})", server.friendly_name, server.url);
        self.current_server = Some(server);
        Ok(())
    }

    /// Browse a container (folder) on the connected DLNA server
    /// Equivalent to mpvDLNA.py browse() function
    ///
    /// object_id: Container ID to browse ("0" for root)
    /// count: Maximum number of items to return (0 = all)
    pub fn browse(&self, object_id: &str, count: u32) -> Result<Vec<DlnaItem>, Box<dyn Error>> {
        let server = self.current_server.as_ref()
            .ok_or("Not connected to any DLNA server")?;

        self.runtime.block_on(async {
            println!("Browsing container '{}' on server '{}'...", object_id, server.friendly_name);

            // Load the device from URL
            let uri: Uri = server.url.parse()
                .map_err(|e| format!("Invalid URI: {}", e))?;
            let device = rupnp::Device::from_url(uri).await?;

            // Get ContentDirectory service
            let content_dir = device.find_service(&URN::service("schemas-upnp-org", "ContentDirectory", 1))
                .ok_or("ContentDirectory service not found")?;

            // Call Browse action (equivalent to Python device.ContentDirectory.Browse())
            let browse_result = content_dir.action(
                device.url(),
                "Browse",
                &format!(
                    r#"<ObjectID>{}</ObjectID>
                       <BrowseFlag>BrowseDirectChildren</BrowseFlag>
                       <Filter>*</Filter>
                       <StartingIndex>0</StartingIndex>
                       <RequestedCount>{}</RequestedCount>
                       <SortCriteria></SortCriteria>"#,
                    object_id, count
                )
            ).await?;

            // Parse DIDL-Lite XML response
            let result_xml = browse_result.get("Result")
                .ok_or("No Result in Browse response")?;

            println!("Browse response received, parsing XML...");
            let items = self.parse_didl_lite(result_xml)?;

            println!("Found {} items in container '{}'", items.len(), object_id);
            Ok(items)
        })
    }

    /// Parse DIDL-Lite XML format used by DLNA/UPnP
    /// Equivalent to Python lxml etree parsing in mpvDLNA.py
    fn parse_didl_lite(&self, xml: &str) -> Result<Vec<DlnaItem>, Box<dyn Error>> {
        use roxmltree::Document;

        let doc = Document::parse(xml)?;
        let mut items = Vec::new();

        // Namespace shortcuts (DIDL-Lite uses multiple namespaces)
        let dc_ns = "http://purl.org/dc/elements/1.1/";
        let _upnp_ns = "urn:schemas-upnp-org:metadata-1-0/upnp/";  // Reserved for future use

        // Parse containers (folders) - equivalent to Python root.findall("./container", root.nsmap)
        for node in doc.descendants() {
            if node.tag_name().name() == "container" {
                let id = node.attribute("id")
                    .unwrap_or("unknown")
                    .to_string();

                // Get title from dc:title element
                let title = node.descendants()
                    .find(|n| n.tag_name().name() == "title" && n.tag_name().namespace() == Some(dc_ns))
                    .and_then(|n| n.text())
                    .unwrap_or("untitled")
                    .to_string();

                items.push(DlnaItem {
                    id,
                    title,
                    is_container: true,
                    url: None,
                });
            }

            // Parse items (files) - equivalent to Python root.findall("./item", root.nsmap)
            if node.tag_name().name() == "item" {
                let id = node.attribute("id")
                    .unwrap_or("unknown")
                    .to_string();

                // Get title from dc:title element
                let title = node.descendants()
                    .find(|n| n.tag_name().name() == "title" && n.tag_name().namespace() == Some(dc_ns))
                    .and_then(|n| n.text())
                    .unwrap_or("untitled")
                    .to_string();

                // Get streaming URL from <res> element (contains the actual media URL)
                let url = node.descendants()
                    .find(|n| n.tag_name().name() == "res")
                    .and_then(|n| n.text())
                    .map(|s| s.to_string());

                items.push(DlnaItem {
                    id,
                    title,
                    is_container: false,
                    url,
                });
            }
        }

        Ok(items)
    }

}

impl Default for DlnaClient {
    fn default() -> Self {
        Self::new().expect("Failed to create DlnaClient")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dlna_discovery() {
        let client = DlnaClient::new().unwrap();

        println!("\n=== Testing DLNA Server Discovery ===");
        match client.discover_servers(5) {
            Ok(servers) => {
                println!("Found {} DLNA server(s):", servers.len());
                for (i, server) in servers.iter().enumerate() {
                    println!("  [{}] {} - {}", i+1, server.friendly_name, server.url);
                }
            }
            Err(e) => {
                println!("Discovery failed: {}", e);
            }
        }
    }

    #[test]
    fn test_dlna_browse_root() {
        let mut client = DlnaClient::new().unwrap();

        println!("\n=== Testing DLNA Browse (Root) ===");

        // Discover servers
        let servers = client.discover_servers(5).expect("Discovery failed");
        if servers.is_empty() {
            println!("No servers found - skipping browse test");
            return;
        }

        let server = servers.first().unwrap();
        println!("Using server: {} ({})", server.friendly_name, server.url);

        // Connect
        client.connect(server.clone()).expect("Connect failed");

        // Browse root
        match client.browse("0", 0) {
            Ok(items) => {
                println!("Root contains {} items:", items.len());
                for item in items.iter().take(10) {
                    let type_str = if item.is_container { "📁" } else { "🎬" };
                    println!("  {} {} (id: {})", type_str, item.title, item.id);
                }
            }
            Err(e) => {
                println!("Browse failed: {}", e);
            }
        }
    }
}
