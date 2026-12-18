#![deny(clippy::unwrap_used)]
#![deny(unused_mut)]
mod client_handler;
mod db;
mod macros;
mod query;
use crate::db::DbExt;
use anyhow::anyhow;
use async_sqlite::PoolBuilder;
use lib8080_msg::*;
use log::LevelFilter;
use std::collections::HashMap;
use std::env::{self, home_dir};
use std::io::ErrorKind;
use std::path::Path;
use std::process::id as pid;
use std::sync::Arc;
use temp_dir::TempDir;
use tokio::io::{self, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::signal::ctrl_c;
use tokio::sync::Mutex;
use tokio::sync::{broadcast, mpsc};
use tokio::task::AbortHandle;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
const N_MOST_RECENT: u32 = 30;
// sha256 hash
type ID = [u8; 32];
trait AbortExt {
    /// abort all currently running threads
    fn abort_all(&self);
}
impl AbortExt for [AbortHandle] {
    fn abort_all(&self) {
        for handle in self.iter() {
            handle.abort();
        }
    }
}
// TODO: add timeout to tls handshake
type ThreadBook = Arc<Mutex<Vec<AbortHandle>>>;
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = env::args();
    args.next();
    let cert_file = args
        .next()
        .ok_or_else(|| anyhow!("missing certificate file argument!"))?;
    let private_key_file = args
        .next()
        .ok_or_else(|| anyhow!("missing private key file argument!"))?;
    let config = Arc::new(
        ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                CertificateDer::pem_file_iter(cert_file)?.collect::<Result<_, _>>()?,
                PrivateKeyDer::from_pem_file(private_key_file)?,
            )?,
    );
    let acceptor = TlsAcceptor::from(config.clone());
    // init the logger
    pretty_env_logger::formatted_builder()
        .filter_level(LevelFilter::Info)
        .init();
    let listener = TcpListener::bind("0.0.0.0:0").await?;
    let port = listener.local_addr()?.port();
    let mut db_path = home_dir().unwrap_or_default();
    db_path.push("8080_msg.db");
    let db_client = PoolBuilder::new().path(&db_path).open().await?;
    db_client.conn(|conn| {
        conn.execute("CREATE TABLE IF NOT EXISTS Messages(id INTEGER PRIMARY KEY, user TEXT NOT NULL, message TEXT NOT NULL)", ())
    }).await?;
    let file_cache = TempDir::with_prefix(format!("8080_MSG_CACHE_{}", pid()))?;
    let cache_path: &'static Path = Box::leak(file_cache.path().to_path_buf().into_boxed_path());
    let thread_book: ThreadBook = Arc::new(Mutex::new(Vec::new()));
    let (msg_send, msg_recv) = broadcast::channel::<Arc<Packet>>(50);
    let (query_send, query_recv) = mpsc::channel::<query::Query>(50);
    let thread_clone = Arc::clone(&thread_book);
    let pool_clone = db_client.clone();
    #[cfg(debug_assertions)]
    log::info!("temp folder: {}", cache_path.display());
    log::info!("connect to port: {port}");
    // connection listening thread
    let listener_handle = tokio::spawn(async move {
        let thread_book = thread_clone;
        let db_client = pool_clone;
        loop {
            let (connection, _) = match listener.accept().await {
                Ok(c) => c,
                Err(e) => {
                    log_and!(return, "error", "failed to connect to user: {e}");
                }
            };
            let stream = match acceptor.accept(connection).await {
                Ok(s) => s,
                Err(e) => {
                    log_and!(return, "error", "failed to connect to user: {e}");
                }
            };
            let (mut reader, mut writer) = io::split(stream);
            let sender_clone = query_send.clone();
            let recv_clone = msg_recv.resubscribe();
            let db_clone = db_client.clone();
            // each connection gets its own thread could be prone to ddos attacks maybe?
            // TODO: maker user limit configurable
            let handle = tokio::spawn(async move {
                let db_client = db_clone;
                let query_sender = sender_clone;
                let mut msg_recv = recv_clone;
                let (uid, uname) =
                    match client_handler::register_user(&mut reader, &query_sender).await {
                        Ok(id) => id,
                        Err(e) => log_and!(return, "error", "failed to register user: {e}"),
                    };
                if let Err(e) = db_client
                    .send_n_most_recent(N_MOST_RECENT, &mut writer)
                    .await
                {
                    log::warn!("failed to send {N_MOST_RECENT} most recent messages: {e}");
                }
                loop {
                    let fut = Packet::read_async(&mut reader);
                    tokio::pin!(fut);
                    let result = loop {
                        tokio::select! {
                            result = &mut fut => break result,
                            result = msg_recv.recv() => {
                                let Ok(packet) = result else {
                                    continue;
                                };
                                if packet.get_inner_msg().expect("has msg").get_username() == uname {
                                    // clients should display their own messages
                                    continue;
                                }
                                let data = Vec::try_from(packet.as_ref()).unwrap_or_default();
                                let _ = writer.write_all(&data).await;
                                let _ = writer.flush().await;
                            }
                        }
                    };
                    let data = match result {
                        Ok(p) => p,
                        Err(e) if let ErrorKind::Other = e.kind() => {
                            let err: serde_json::Error = e
                                .downcast()
                                .expect("if errorkind is other, then its a serde error");
                            log_and!(continue, "warn", "failed to parse request: {err}");
                        }
                        Err(_) => {
                            client_handler::handle_closed_client(query_sender, uid).await;
                            return;
                        }
                    };
                    let (query, recv) = query::Query::new(data, uid);
                    let _ = query_sender.send(query).await;
                    let result = recv.await.expect("should not close before sending");
                    let data = match result {
                        Ok(d) => d,
                        Err(e) => Vec::try_from(&Packet::Msg(e.into())).unwrap_or_default(),
                    };
                    let _ = writer.write_all(&data).await;
                    let _ = writer.flush().await;
                }
            });
            thread_book.lock().await.push(handle.abort_handle());
        }
    });
    // query handler
    let query_handle = tokio::spawn(async move {
        let mut state = query::HandlerState {
            user_book: HashMap::new(),
            file_book: HashMap::new(),
            receiver: query_recv,
            msg_sender: msg_send,
            cache_path,
            port,
            db_pool: db_client,
        };
        // can only be None when aborting the other threads
        while let Some(query) = state.receiver.recv().await {
            let _ = query.process_and_send(&mut state).await;
        }
    });
    let mut thread_handle = thread_book.lock().await;
    thread_handle.push(query_handle.abort_handle());
    thread_handle.push(listener_handle.abort_handle());
    drop(thread_handle);
    // the main thread waits for control-c
    ctrl_c().await?;
    thread_book.lock().await.abort_all();
    Ok(())
}
