//! The internal library for server_8080 and tty_8080.  
//! More usage examples will come when the guide on making a custom client is finished.  
//!
//! # async
//! If you want to use any async function from this crate, you have to enable the async feature AND use tokio as your async runtime.
#![deny(missing_docs)]
#![cfg_attr(docsrs, feature(doc_cfg))]
use serde::Deserialize;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::alloc::Allocator;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File, FileTimes};
use std::io::ErrorKind;
use std::io::{self, Read, Write};
#[cfg(feature = "async")]
use std::marker::Unpin;
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;
#[cfg(feature = "async")]
use tokio::fs::{self as async_fs, File as AsyncFile, FileTimes as AsyncTimes};
#[cfg(feature = "async")]
use tokio::io::{AsyncReadExt, AsyncWriteExt};
// could change into a TinyStr in the future
/// The type representing a username.
///
/// It is not guaranteed that this type will always be a String.
pub type Username = String;
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
/// Represents a message.
pub struct Message {
    /// The user who send the message.
    user: Username,
    /// The actual message.
    ///
    /// The message must be valid utf-8.
    msg: String,
}
impl Message {
    #[inline]
    /// Get a reference to the username.
    pub fn get_username(&self) -> &str {
        &self.user
    }
    #[inline]
    /// Get a reference to the message.
    pub fn get_message(&self) -> &str {
        &self.msg
    }
    /// Create a new message.
    pub fn new(user: &str, msg: &str) -> Self {
        Self {
            user: user.to_string(),
            msg: msg.to_string(),
        }
    }
    /// Create a new message from owned Strings.
    #[inline]
    pub fn new_from_owned(user: String, msg: String) -> Self {
        Self { user, msg }
    }
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.msg)
    }
}
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
/// File metadata.
pub struct Metadata {
    file_extension: Option<String>,
    name: String,
    accessed: Option<SystemTime>,
    last_modified: Option<SystemTime>,
}
impl Metadata {
    /// Get the file extension.
    pub fn extension(&self) -> Option<&str> {
        self.file_extension.as_deref()
    }
    /// Get the file name.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Sets a new name.
    pub fn set_name(&mut self, new: &str) {
        self.name = new.to_string();
    }
    /// Get the last accessed time.
    pub fn last_accessed(&self) -> Option<SystemTime> {
        self.accessed
    }
    /// Get the last modified time.
    pub fn last_modified(&self) -> Option<SystemTime> {
        self.last_modified
    }
}
impl fmt::Display for Metadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(ref extension) = self.file_extension {
            writeln!(f, "name: {}", self.name)?;
            write!(f, "extension: {}", extension)?;
        } else {
            write!(f, "name: {}", self.name)?;
        }
        Ok(())
    }
}
#[cfg(feature = "async")]
trait PathBufExt {
    async fn is_dir_async(&self) -> io::Result<bool>;
}
#[cfg(feature = "async")]
impl PathBufExt for PathBuf {
    #[inline]
    async fn is_dir_async(&self) -> io::Result<bool> {
        async_fs::metadata(self).await.map(|m| m.is_dir())
    }
}
/// A file send by a user.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct UserFile {
    data: Vec<u8>,
    metadata: Metadata,
}
impl UserFile {
    /// Create a new UserFile.
    pub fn new<P: AsRef<OsStr> + ?Sized>(path: &P) -> io::Result<Self> {
        let path = Path::new(path);
        let file_extension = path.extension().map(|s| format!("{}", s.display()));
        let name = match path.file_name() {
            Some(s) => format!("{}", s.display()),
            None => return Err(ErrorKind::InvalidFilename.into()),
        };
        let metadata = fs::metadata(path)?;
        if !metadata.is_file() {
            return Err(ErrorKind::IsADirectory.into());
        }
        let accessed = metadata.accessed().ok();
        let last_modified = metadata.modified().ok();
        let data = fs::read(path)?;
        let metadata = Metadata {
            file_extension,
            name,
            accessed,
            last_modified,
        };
        Ok(Self { data, metadata })
    }
    #[cfg(feature = "async")]
    #[cfg_attr(docsrs, doc(cfg(feature = "async")))]
    /// Create a new UserFile asyncly.
    ///
    /// Note that this function only works if you use tokio as the async runtime.
    pub async fn new_async<P: AsRef<OsStr> + ?Sized>(path: &P) -> io::Result<Self> {
        let path = Path::new(path);
        let file_extension = path.extension().map(|s| format!("{}", s.display()));
        let name = match path.file_name() {
            Some(s) => format!("{}", s.display()),
            None => return Err(ErrorKind::InvalidFilename.into()),
        };
        let metadata = async_fs::metadata(path).await?;
        if !metadata.is_file() {
            return Err(ErrorKind::IsADirectory.into());
        }
        let accessed = metadata.accessed().ok();
        let last_modified = metadata.modified().ok();
        let data = async_fs::read(path).await?;
        let metadata = Metadata {
            file_extension,
            name,
            accessed,
            last_modified,
        };
        Ok(Self { data, metadata })
    }
    /// Write a UserFile to disk.
    pub fn write_to_disk(&self, path: &mut PathBuf, file_name: Option<&str>) -> io::Result<()> {
        if !path.is_dir() {
            return Err(ErrorKind::NotADirectory.into());
        }
        path.push(file_name.unwrap_or(&self.metadata.name));
        let mut file = File::create_new(path)?;
        file.write_all(&self.data)?;
        let times = FileTimes::new();
        let accessed = self.metadata.accessed.unwrap_or_else(SystemTime::now);
        let modified = self.metadata.last_modified.unwrap_or_else(SystemTime::now);
        file.set_times(times.set_accessed(accessed).set_modified(modified))?;
        Ok(())
    }
    #[cfg(feature = "async")]
    #[cfg_attr(docsrs, doc(cfg(feature = "async")))]
    /// Write a UserFile to disk asyncly.
    ///
    /// Note that this function only works if you use tokio as the async runtime.
    pub async fn write_to_disk_async(
        &self,
        path: &mut PathBuf,
        file_name: Option<&str>,
    ) -> io::Result<()> {
        if !path.is_dir_async().await? {
            return Err(ErrorKind::NotADirectory.into());
        }
        path.push(file_name.unwrap_or(&self.metadata.name));
        let mut file = AsyncFile::create_new(path).await?;
        file.write_all(&self.data).await?;
        file.flush().await?;
        let times = AsyncTimes::new();
        let accessed = self.metadata.accessed.unwrap_or_else(SystemTime::now);
        let modified = self.metadata.last_modified.unwrap_or_else(SystemTime::now);
        file.set_times(times.set_accessed(accessed).set_modified(modified))
            .await?;
        Ok(())
    }
    /// Calculate the sha256 hash of the file.
    pub fn sha256_hash(&self) -> String {
        hex::encode(Sha256::digest(&self.data))
    }
}
impl Deref for UserFile {
    type Target = Metadata;
    fn deref(&self) -> &Self::Target {
        &self.metadata
    }
}
impl DerefMut for UserFile {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.metadata
    }
}
/// A message with a file.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct FileTransfer {
    msg: Message,
    file: UserFile,
}
impl fmt::Display for FileTransfer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.msg)
    }
}
impl FileTransfer {
    /// Create a new FileTransfer.
    pub fn new(msg: Message, file: UserFile) -> Self {
        Self { msg, file }
    }
    /// Get a reference to the inner file.
    pub fn get_file(&self) -> &UserFile {
        &self.file
    }
    /// Get a reference to the inner message.
    pub fn get_message(&self) -> &Message {
        &self.msg
    }
    /// Convert a UserFile into a Packet::FileMsg
    pub fn into_file_msg(self) -> Packet {
        let message = self.msg;
        let file = self.file;
        let id = file.sha256_hash();
        let metadata = file.metadata;
        Packet::FileMsg {
            message,
            metadata,
            id,
        }
    }
    /// Returns the inner UserFile while taking self
    #[inline(always)]
    pub fn into_user_file(self) -> UserFile {
        self.file
    }
}
/// Error when trying to convert a &str into a UserPrivilege.
#[derive(Debug)]
pub struct InvalidUserPrivilege<'a>(&'a str);
impl fmt::Display for InvalidUserPrivilege<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is not a valid user privilege", self.0)
    }
}
/// Represents what a [`User`] can and can't do.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub enum UserPrivilege {
    /// Only read.
    ReadOnly,
    #[default]
    /// Read + write, is the default privilege.
    Normal,
    /// Read + write + kick + change user privilege.
    Admin,
}
impl<'a> TryFrom<&'a str> for UserPrivilege {
    type Error = InvalidUserPrivilege<'a>;
    fn try_from(value: &'a str) -> Result<Self, Self::Error> {
        match value {
            "read_only" => Ok(UserPrivilege::ReadOnly),
            "normal" => Ok(UserPrivilege::Normal),
            "admin" => Ok(UserPrivilege::Admin),
            _ => Err(InvalidUserPrivilege(value)),
        }
    }
}
impl fmt::Display for UserPrivilege {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            UserPrivilege::ReadOnly => write!(f, "read_only"),
            UserPrivilege::Normal => write!(f, "normal"),
            UserPrivilege::Admin => write!(f, "admin"),
        }
    }
}
/// A user.
#[derive(Debug, Clone)]
pub struct User {
    /// The name of the user.
    name: Username,
    /// The privilege of the user, see [`UserPrivilege`].
    privilege: UserPrivilege,
}
impl User {
    #[inline]
    /// Get the privilege of the user.
    pub const fn get_privilege(&self) -> UserPrivilege {
        self.privilege
    }
    #[inline]
    /// Set the privilege of the user.
    pub const fn set_privilege(&mut self, privilege: UserPrivilege) {
        self.privilege = privilege;
    }
    #[inline]
    /// Get a reference to the username of the user.
    pub fn get_username(&self) -> &str {
        &self.name
    }
    #[inline]
    /// Create a new User.
    pub fn new(name: &str, privilege: Option<UserPrivilege>) -> Self {
        let privilege = privilege.unwrap_or_default();
        Self {
            name: name.to_string(),
            privilege,
        }
    }
}
#[derive(Serialize, Deserialize, Debug, Clone)]
/// Data which client(s) and the server can send to each other.
pub enum Packet {
    /// client: signals that a client wants to exit
    Exit,
    /// client: signals that a client wants to join
    Join(Username),
    /// client: requests the port to connect to
    GetPort,
    /// client: asks the server to kick a certain person
    Kick(Username),
    /// client: asks the server to change the privilege of a certain user  
    SetPrivilege(Username, UserPrivilege),
    /// client + server: sends a message to a client or the server
    Msg(Message),
    /// client + server: send a file to a recipient
    ///
    /// note that if this is from server to client, then the message is going to be empty
    File(FileTransfer),
    /// server: send the message of a File to the clients
    FileMsg {
        /// The message of the File.
        message: Message,
        /// The metadata of the File.
        metadata: Metadata,
        /// the sha256 hash of the File used to fetch it.
        id: String,
    },
    /// client: asks the server to fetch a file
    FetchFile {
        /// the sha256 hash of the file to fetch
        id: String,
    },
}
impl Packet {
    /// Read a [`Packet`] from a reader.
    pub fn read<R: Read>(reader: &mut R) -> io::Result<Self> {
        let mut size = [0u8; 4];
        reader.read_exact(&mut size)?;
        let size = u32::from_be_bytes(size) as usize;
        let mut data = vec![0u8; size];
        reader.read_exact(&mut data)?;
        serde_json::from_slice(&data).map_err(io::Error::other)
    }
    /// Read a [`Packet`] from a reader
    #[cfg(feature = "async")]
    #[cfg_attr(docsrs, doc(cfg(feature = "async")))]
    pub async fn read_async<R: AsyncReadExt + Unpin>(reader: &mut R) -> io::Result<Self> {
        let size = reader.read_u32().await? as usize;
        let mut data = vec![0u8; size];
        reader.read_exact(&mut data).await?;
        serde_json::from_slice(&data).map_err(io::Error::other)
    }
    /// Write a packet to a vec
    pub fn write_to_vec<A: Allocator>(
        &self,
        stream: &mut Vec<u8, A>,
    ) -> Result<(), serde_json::Error> {
        let original_len = stream.len();
        // make room for the size
        for _ in 0..4 {
            stream.push(0);
        }
        let start_of_data = stream.len();
        if let Err(e) = serde_json::to_writer(&mut *stream, self) {
            stream.truncate(original_len);
            return Err(e);
        }
        let size = (stream[start_of_data..].len() as u32).to_be_bytes();
        stream[start_of_data - 4..start_of_data].copy_from_slice(&size);
        Ok(())
    }
    /// Send a [`Packet`] to a writer.
    pub fn send<W: Write>(&self, stream: &mut W) -> io::Result<()> {
        let data_as_bytes = Vec::try_from(self).map_err(io::Error::other)?;
        stream.write_all(&data_as_bytes)?;
        stream.flush()
    }
    /// Send a [`Packet`] to an async writer.
    ///
    /// Note that This function only works on async writers which implement tokio's [`AsyncWriteExt`](https://docs.rs/tokio/latest/tokio/io/trait.AsyncWriteExt.html) trait.  
    /// If you want to send a packet to a non-tokio async writer, then you can convert the packet to a [`Vec<u8>`](https://doc.rust-lang.org/std/vec/struct.Vec.html):
    /// ``` rust
    /// # use lib8080_msg::Packet;
    /// let packet = Packet::Exit;
    /// let packet_as_bytes = Vec::from(&packet);
    /// ```  
    // TODO: allow all async writers?
    #[cfg(feature = "async")]
    #[cfg_attr(docsrs, doc(cfg(feature = "async")))]
    pub async fn send_async<W: AsyncWriteExt + Unpin>(&self, stream: &mut W) -> io::Result<()> {
        let data_as_bytes = Vec::try_from(self).map_err(io::Error::other)?;
        stream.write_all(&data_as_bytes).await?;
        stream.flush().await
    }
    /// Get the inner [`Message`] of a [`Packet`].
    ///
    /// Returns None if self ≠ Packet::Msg or Packet::File or Packet::FileMsg.
    pub fn get_inner_msg(&self) -> Option<&Message> {
        match self {
            Packet::Msg(msg) => Some(msg),
            Packet::File(file) => Some(file.get_message()),
            Packet::FileMsg { message, .. } => Some(message),
            _ => None,
        }
    }
}
impl TryFrom<&Packet> for Vec<u8> {
    type Error = serde_json::Error;
    fn try_from(value: &Packet) -> Result<Self, Self::Error> {
        let mut vec = Vec::with_capacity(4);
        value.write_to_vec(&mut vec)?;
        Ok(vec)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::assert_matches;
    #[test]
    fn send_test() {
        let packet = Packet::GetPort;
        let packet_as_bytes = Vec::try_from(&packet).unwrap();
        let mut should_be_same_as_packet: Vec<u8> = Vec::with_capacity(packet_as_bytes.len());
        packet.send(&mut should_be_same_as_packet).unwrap();
        assert_eq!(should_be_same_as_packet, packet_as_bytes);
    }
    #[test]
    fn inner_msg_fail_test() {
        let packet = Packet::Exit;
        assert_matches!(packet.get_inner_msg(), None);
    }
}
