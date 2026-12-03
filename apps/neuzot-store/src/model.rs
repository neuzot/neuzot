use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Space {
    pub id: i64,
    pub name: String,
    pub intent: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoreObject {
    pub id: i64,
    pub title: String,
    pub backing_path: String,
    pub mime_type: String,
    pub tags: Vec<String>,
    pub spaces: Vec<String>,
    pub last_used_at: i64,
}

/// A Mercury OS Flow: a reusable workflow context bound to a Space.
/// Activating a Flow switches Space + MangoWC tag and launches its workspace commands.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Flow {
    pub id: i64,
    pub space_name: String,
    pub name: String,
    pub description: String,
    pub commands: Vec<String>,
    pub position: i64,
}
