//! Versioned, atomically committed resource graphs.

use hashbrown::{HashMap, HashSet};

use crate::error::{Result, TetraError};

/// A node in a [`ResourceGraph`].
///
/// A node owns one loaded resource and may refer to other resources by key.
/// Those references make it possible to represent relationships such as a
/// material referring to one or more textures.
#[derive(Debug, Clone)]
pub struct ResourceNode<K, T> {
    value: T,
    dependencies: HashSet<K>,
}

impl<K, T> ResourceNode<K, T> {
    /// Creates a node containing a resource with no dependencies.
    pub fn new(value: T) -> ResourceNode<K, T> {
        ResourceNode {
            value,
            dependencies: HashSet::new(),
        }
    }

    /// Creates a node containing a resource and its dependency keys.
    pub fn with_dependencies<I>(value: T, dependencies: I) -> ResourceNode<K, T>
    where
        I: IntoIterator<Item = K>,
        K: std::hash::Hash + Eq,
    {
        ResourceNode {
            value,
            dependencies: dependencies.into_iter().collect(),
        }
    }

    /// Gets a reference to the resource held by this node.
    pub fn value(&self) -> &T {
        &self.value
    }

    /// Gets the keys of the resources this node depends on.
    pub fn dependencies(&self) -> impl Iterator<Item = &K> {
        self.dependencies.iter()
    }
}

/// A versioned collection of resources that can be replaced atomically.
///
/// Reads always see the most recently committed graph. A reload is built in a
/// separate staging area first: if any resource fails to load, or if the
/// resulting graph refers to a missing dependency, the staged data is discarded
/// and the previously committed graph remains available.
///
/// The existing loading APIs are used inside the reload callback. For example,
/// replacing a texture at the same path can be modeled as loading the new GPU
/// resource before the old one is removed from the committed graph:
///
/// ```no_run
/// # use std::path::Path;
/// # use tetra::graphics::Texture;
/// # use tetra::resource::ResourceGraph;
/// # use tetra::{Context, Result};
/// # fn example(ctx: &mut Context) -> Result {
/// let path = Path::new("assets/player.png");
/// let mut graph = ResourceGraph::new();
///
/// graph.reload(|stager| {
///     let texture = Texture::new(ctx, path)?;
///     stager.add(path, texture)
/// })?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct ResourceGraph<K, T> {
    version: u64,
    nodes: HashMap<K, ResourceNode<K, T>>,
}

impl<K, T> ResourceGraph<K, T>
where
    K: std::hash::Hash + Eq,
{
    /// Creates an empty resource graph.
    pub fn new() -> ResourceGraph<K, T> {
        ResourceGraph {
            version: 0,
            nodes: HashMap::new(),
        }
    }

    /// Gets the version number of the currently committed graph.
    ///
    /// The version starts at zero and is incremented only after a reload has
    /// been committed successfully. A failed reload leaves it unchanged.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Returns `true` if the committed graph contains a resource with `key`.
    pub fn contains_key(&self, key: &K) -> bool {
        self.nodes.contains_key(key)
    }

    /// Gets the node stored with `key`.
    pub fn node(&self, key: &K) -> Option<&ResourceNode<K, T>> {
        self.nodes.get(key)
    }

    /// Gets the resource stored with `key`.
    pub fn get(&self, key: &K) -> Option<&T> {
        self.nodes.get(key).map(|node| &node.value)
    }

    /// Iterates over the keys and nodes in the committed graph.
    pub fn iter(&self) -> impl Iterator<Item = (&K, &ResourceNode<K, T>)> {
        self.nodes.iter()
    }

    /// Gets the number of resources in the committed graph.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Returns `true` if the committed graph contains no resources.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Builds and commits a replacement for the entire graph.
    ///
    /// The loader receives a [`ResourceGraphStager`], which writes only to the
    /// staged graph. Nothing visible through [`get`](Self::get) changes until
    /// the loader returns successfully and all dependencies have been
    /// validated.
    pub fn reload<F>(&mut self, load: F) -> Result
    where
        F: FnOnce(&mut ResourceGraphStager<'_, K, T>) -> Result,
    {
        let mut staged = HashMap::new();
        load(&mut ResourceGraphStager { nodes: &mut staged })?;

        validate_dependencies(&staged)?;

        self.nodes = staged;
        self.version += 1;

        Ok(())
    }

    /// Builds and commits an update for part of the graph.
    ///
    /// Resources that are not staged retain their previously committed nodes.
    /// As with [`reload`](Self::reload), a loader or validation failure drops
    /// the entire staged update, leaving the committed graph untouched.
    pub fn reload_partial<F>(&mut self, load: F) -> Result
    where
        F: FnOnce(&mut ResourceGraphStager<'_, K, T>) -> Result,
    {
        let mut staged = HashMap::new();
        load(&mut ResourceGraphStager { nodes: &mut staged })?;

        for node in staged.values() {
            validate_node_dependencies(node, &staged, &self.nodes)?;
        }

        self.nodes.extend(staged);
        self.version += 1;

        Ok(())
    }
}

impl<K, T> Default for ResourceGraph<K, T>
where
    K: std::hash::Hash + Eq,
{
    fn default() -> Self {
        Self::new()
    }
}

/// A staging area for a not-yet-committed resource graph.
#[derive(Debug)]
pub struct ResourceGraphStager<'a, K, T> {
    nodes: &'a mut HashMap<K, ResourceNode<K, T>>,
}

impl<'a, K, T> ResourceGraphStager<'a, K, T>
where
    K: std::hash::Hash + Eq,
{
    /// Adds a resource with no dependencies to the staged graph.
    pub fn add(&mut self, key: K, value: T) -> Result {
        self.add_node(key, ResourceNode::new(value))
    }

    /// Adds a resource and its dependency keys to the staged graph.
    pub fn add_with_dependencies<I>(&mut self, key: K, value: T, dependencies: I) -> Result
    where
        I: IntoIterator<Item = K>,
    {
        self.add_node(key, ResourceNode::with_dependencies(value, dependencies))
    }

    /// Adds a complete node to the staged graph.
    pub fn add_node(&mut self, key: K, node: ResourceNode<K, T>) -> Result {
        if self.nodes.contains_key(&key) {
            return Err(TetraError::PlatformError(
                "resource graph key was added more than once during a reload".to_string(),
            ));
        }

        self.nodes.insert(key, node);
        Ok(())
    }

    /// Returns the number of nodes staged so far.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Returns `true` if no nodes have been staged.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

fn validate_dependencies<K, T>(nodes: &HashMap<K, ResourceNode<K, T>>) -> Result
where
    K: std::hash::Hash + Eq,
{
    for node in nodes.values() {
        validate_node_dependencies(node, nodes, nodes)?;
    }

    Ok(())
}

fn validate_node_dependencies<K, T>(
    node: &ResourceNode<K, T>,
    staged: &HashMap<K, ResourceNode<K, T>>,
    committed: &HashMap<K, ResourceNode<K, T>>,
) -> Result
where
    K: std::hash::Hash + Eq,
{
    for dependency in &node.dependencies {
        if !staged.contains_key(dependency) && !committed.contains_key(dependency) {
            return Err(TetraError::PlatformError(
                "resource graph node has a missing dependency".to_string(),
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successful_reload_commits_a_new_version() {
        let mut graph: ResourceGraph<&'static str, u8> = ResourceGraph::new();

        graph
            .reload(|stager| {
                stager.add("texture", 1)?;
                stager.add_with_dependencies("material", 2, ["texture"])?;
                Ok(())
            })
            .unwrap();

        assert_eq!(graph.version(), 1);
        assert_eq!(graph.get(&"texture"), Some(&1));
        assert_eq!(graph.get(&"material"), Some(&2));

        graph
            .reload(|stager| {
                stager.add("texture", 3)?;
                stager.add_with_dependencies("material", 4, ["texture"])?;
                Ok(())
            })
            .unwrap();

        assert_eq!(graph.version(), 2);
        assert_eq!(graph.get(&"texture"), Some(&3));
        assert_eq!(graph.get(&"material"), Some(&4));
    }

    #[test]
    fn failed_reload_keeps_the_committed_graph_and_version() {
        let mut graph: ResourceGraph<&'static str, u8> = ResourceGraph::new();

        graph
            .reload(|stager| {
                stager.add("texture", 1)?;
                Ok(())
            })
            .unwrap();

        let result = graph.reload(|stager| {
            stager.add("texture", 2)?;
            stager.add_with_dependencies("material", 3, ["texture"])?;
            Err(TetraError::PlatformError("simulated load failure".into()))
        });

        assert!(result.is_err());
        assert_eq!(graph.version(), 1);
        assert_eq!(graph.get(&"texture"), Some(&1));
        assert!(!graph.contains_key(&"material"));
    }

    #[test]
    fn missing_dependency_does_not_commit_partial_graph() {
        let mut graph: ResourceGraph<&'static str, u8> = ResourceGraph::new();

        graph.reload(|stager| stager.add("texture", 1)).unwrap();

        let result = graph.reload(|stager| {
            stager.add_with_dependencies("material", 2, ["missing_texture"])?;
            Ok(())
        });

        assert!(result.is_err());
        assert_eq!(graph.version(), 1);
        assert!(!graph.contains_key(&"material"));
        assert_eq!(graph.get(&"texture"), Some(&1));
    }

    #[test]
    fn duplicate_keys_fail_before_commit() {
        let mut graph: ResourceGraph<&'static str, u8> = ResourceGraph::new();

        let result = graph.reload(|stager| {
            stager.add("texture", 1)?;
            stager.add("texture", 2)
        });

        assert!(result.is_err());
        assert_eq!(graph.version(), 0);
        assert!(graph.is_empty());
    }

    #[test]
    fn partial_reload_can_keep_untracked_resources() {
        let mut graph: ResourceGraph<&'static str, u8> = ResourceGraph::new();

        graph
            .reload(|stager| {
                stager.add("texture", 1)?;
                stager.add_with_dependencies("material", 2, ["texture"])?;
                Ok(())
            })
            .unwrap();

        graph
            .reload_partial(|stager| stager.add("texture", 3))
            .unwrap();

        assert_eq!(graph.version(), 2);
        assert_eq!(graph.get(&"texture"), Some(&3));
        assert_eq!(graph.get(&"material"), Some(&2));
    }

    #[test]
    fn failed_partial_reload_does_not_expose_any_staged_resource() {
        let mut graph: ResourceGraph<&'static str, u8> = ResourceGraph::new();

        graph.reload(|stager| stager.add("texture", 1)).unwrap();

        let result = graph.reload_partial(|stager| {
            stager.add("new_texture", 2)?;
            Err(TetraError::PlatformError("simulated load failure".into()))
        });

        assert!(result.is_err());
        assert_eq!(graph.version(), 1);
        assert!(!graph.contains_key(&"new_texture"));
        assert_eq!(graph.get(&"texture"), Some(&1));
    }

    #[test]
    fn a_reload_can_be_retried_after_failure() {
        let mut graph: ResourceGraph<&'static str, u8> = ResourceGraph::new();
        let mut attempts = 0;

        let first_result = graph.reload(|stager| {
            stager.add("texture", 1)?;
            attempts += 1;

            if attempts == 1 {
                return Err(TetraError::PlatformError("temporary failure".into()));
            }

            Ok(())
        });

        assert!(first_result.is_err());

        graph.reload(|stager| stager.add("texture", 1)).unwrap();

        assert_eq!(graph.version(), 1);
        assert_eq!(graph.get(&"texture"), Some(&1));
    }
}
