// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::{
    actions::{action_manifest::ActionManifest, dscaction::{DscAction, load_action_manifest}}, discovery::{DiscoveryCache, DiscoveryExtensionCache, DiscoveryManifestCache, discovery_trait::{DiscoveryFilter, DiscoveryKind, ResourceDiscovery}, matches_adapter_requirement}, dscresources::{adapted_resource_manifest::AdaptedDscResourceManifest, dscresource::ResourceCapability, resource_manifest::SetDeleteArgKind}, parser::Statement, resources::resource_invoke::ResourceInvoke, types::{FullyQualifiedTypeName, TypeNameFilter}
};
use crate::configure::{config_doc::{ExecutionKind, ResourceDiscoveryMode}, context::Context, schema_cache::invalidate_resource_schemas};
use crate::dscresources::adapted_resource_manifest::AdaptedPathOrContent;
use crate::dscresources::dscresource::{DscResource, ImplementedAs};
use crate::dscresources::resource_manifest::{Kind, ResourceManifest, SchemaKind};
use crate::dscresources::command_resource::invoke_command;
use crate::dscerror::DscError;
use super::cache::{Invalidation, ManifestCache};
use crate::extensions::dscextension::{self, DscExtension, Capability as ExtensionCapability};
use crate::extensions::extension_manifest::ExtensionManifest;
use crate::functions::try_which::LookupCache;
use crate::progress::{ProgressBar, ProgressFormat};
use crate::schemas::dsc_repo::DscRepoSchema;
use crate::schemas::transforms::idiomaticize_externally_tagged_enum;
use crate::util::{canonicalize_which, get_exe_path};
use crate::settings::{
    fields::ResourcePathResolvedSettings,
    global as global_settings
};
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{collections::{BTreeMap, HashMap, HashSet}, sync::{Arc, LazyLock, Mutex, RwLock, atomic::{AtomicU64, Ordering}}};
use std::env;
use std::ffi::OsStr;
use std::fs::{create_dir_all, read, read_to_string, write};
use std::path::{Path, PathBuf};
use tracing::{debug, info, trace, warn};

// NOTE: if new types of file extensions are added, ensure they are added to `process_discover_args` in `lib/dsc-lib/src/extensions/discover.rs`
pub const DSC_ACTION_EXTENSIONS: [&str; 3] = [".dsc.action.json", ".dsc.action.yaml", ".dsc.action.yml"];
pub const DSC_ADAPTED_RESOURCE_EXTENSIONS: [&str; 3] = [".dsc.adaptedresource.json", ".dsc.adaptedresource.yaml", ".dsc.adaptedresource.yml"];
pub const DSC_EXTENSION_EXTENSIONS: [&str; 3] = [".dsc.extension.json", ".dsc.extension.yaml", ".dsc.extension.yml"];
pub const DSC_MANIFEST_LIST_EXTENSIONS: [&str; 3] = [".dsc.manifests.json", ".dsc.manifests.yaml", ".dsc.manifests.yml"];
pub const DSC_RESOURCE_EXTENSIONS: [&str; 3] = [".dsc.resource.json", ".dsc.resource.yaml", ".dsc.resource.yml"];
pub const DSC_CONFIG_RESOURCE_EXTENSIONS: [&str; 3] = [".dsc.configresource.json", ".dsc.configresource.yaml", ".dsc.configresource.yml"];

static LOCAL_DISCOVERY: LazyLock<RwLock<Arc<LocalDiscovery>>> = LazyLock::new(RwLock::default);
#[derive(Clone)]
struct NetworkSnapshot {
    provider: DscExtension,
    manifests: Arc<[ImportedManifest]>,
    generation: u64,
}

impl NetworkSnapshot {
    fn matches_provider(&self, extension: &DscExtension) -> bool {
        extension.version == self.provider.version && extension.path == self.provider.path
            && extension.manifest == self.provider.manifest
    }
}

static NETWORK_DISCOVERY_RUN: Mutex<()> = Mutex::new(());
static NETWORK_DISCOVERY: Mutex<BTreeMap<FullyQualifiedTypeName, NetworkSnapshot>> = Mutex::new(BTreeMap::new());
static NETWORK_DISCOVERY_GENERATION: AtomicU64 = AtomicU64::new(0);
static LOCAL_DISCOVERY_RUN: Mutex<()> = Mutex::new(());
static LOCAL_DISCOVERY_COMPLETE: Mutex<bool> = Mutex::new(false);
static NEXT_LOCAL_DISCOVERY_SCAN: AtomicU64 = AtomicU64::new(1);
// Extension-only scans can refresh this view without replacing resource discovery's providers.
static EXTENSIONS: LazyLock<RwLock<ProviderDefinitions>> = LazyLock::new(RwLock::default);
static INVALIDATION_GENERATION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn invalidation_generation() -> u64 {
    INVALIDATION_GENERATION.load(Ordering::Acquire)
}

pub(super) fn invalidate(scope: &Invalidation<'_>) {
    let mut complete = LOCAL_DISCOVERY_COMPLETE.lock().unwrap();
    let mut network = NETWORK_DISCOVERY.lock().unwrap();
    *complete = false;
    match scope {
        Invalidation::All | Invalidation::Path(_) => network.clear(),
        Invalidation::Extension(name) => { network.remove(*name); },
    }
    if matches!(scope, Invalidation::All) {
        RESOLVED_RESOURCE_PATHS.write().unwrap().clear();
    }
    let generation = invalidation_generation() + 1;
    invalidate_resource_schemas(generation);
    INVALIDATION_GENERATION.store(generation, Ordering::Release);
}

/// Capture definitions before a request begins, refreshing invalidated definitions without running Discover providers.
pub(crate) fn current_extensions() -> Result<Arc<DiscoveryExtensionCache>, DscError> {
    loop {
        {
            let providers = EXTENSIONS.read().unwrap();
            // Before any discovery or invalidation, preserve the empty fallback.
            if providers.generation.unwrap_or_default() == invalidation_generation() {
                return Ok(Arc::clone(&providers.extensions));
            }
        }
        CommandDiscovery::new(ProgressFormat::None).discover_local(&DiscoveryKind::Extension, &TypeNameFilter::default())?;
    }
}

#[derive(Clone, Default)]
struct ProviderDefinitions {
    generation: Option<u64>,
    scan: u64,
    extensions: Arc<DiscoveryExtensionCache>,
}

#[derive(Clone, Default)]
struct LocalDiscovery {
    providers: ProviderDefinitions,
    resources: DiscoveryCache,
    adapters: DiscoveryCache,
}

fn local_snapshot() -> Arc<LocalDiscovery> {
    Arc::clone(&LOCAL_DISCOVERY.read().unwrap())
}

#[derive(Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[dsc_repo_schema(base_name = "list", folder_path = "manifests")]
#[schemars(transform = Self::transform_export_schema_uris, transform = Self::transform_schema_docs)]
#[serde(rename_all = "camelCase")]
pub struct ManifestList {
    pub actions: Option<Vec<ActionManifest>>,
    pub adapted_resources: Option<Vec<AdaptedDscResourceManifest>>,
    pub resources: Option<Vec<ResourceManifest>>,
    pub extensions: Option<Vec<ExtensionManifest>>,
}

#[allow(clippy::large_enum_variant)]
#[derive(Clone, Deserialize, JsonSchema)]
#[schemars(inline, transform = idiomaticize_externally_tagged_enum)]
pub enum ImportedManifest {
    Action(DscAction),
    Extension(DscExtension),
    Resource(DscResource),
}

#[derive(Clone)]
pub struct CommandDiscovery {
    progress_format: ProgressFormat,
    discovery_mode: ResourceDiscoveryMode,
    invalidation_generation: u64,
    network_resources: DiscoveryCache,
    adapted_resources: DiscoveryCache,
    install: bool,
    pub(crate) execution_type: ExecutionKind,
}

/// Cache for resolved resource paths.
///
/// This cache enables us to compute the directories to search for manifests
/// and executables once, making repeated lookups much quicker. It also
/// avoids the potential munging of the `PATH` environment variable.
///
/// This cache is used and surfaced by [`CommandDiscovery::get_resource_paths`].
static RESOLVED_RESOURCE_PATHS: LazyLock<RwLock<Vec<PathBuf>>> = LazyLock::new(|| RwLock::new(Vec::new()));

impl CommandDiscovery {
    #[must_use]
    pub fn new(progress_format: ProgressFormat) -> CommandDiscovery {
        CommandDiscovery {
            progress_format,
            discovery_mode: ResourceDiscoveryMode::PreDeployment,
            invalidation_generation: invalidation_generation(),
            network_resources: DiscoveryCache::new(),
            adapted_resources: DiscoveryCache::new(),
            install: true,
            execution_type: ExecutionKind::Actual,
        }
    }

    #[must_use]
    pub fn get_extensions(&self) -> DiscoveryExtensionCache { EXTENSIONS.read().unwrap().extensions.as_ref().clone() }

    pub(crate) fn metadata_only(mut self) -> Self {
        self.install = false;
        self
    }

    fn install_resources(&self, resources: &mut DiscoveryCache, providers: &ProviderDefinitions, evicted: &mut bool) -> Result<(), DscError> {
        if !self.install { return Ok(()); }
        let mut context = Context::new();
        context.extensions = providers.extensions.values().cloned().collect();
        for versions in resources.values_mut() {
            for candidate in versions {
                let Some(resource) = candidate.as_dsc_resource() else { continue };
                if let Some(path) = resource.cache_path() {
                    let mut selected = resource.clone();
                    selected.cache_lease = crate::cache::protect_resource(Some(path)).inspect_err(|error| {
                        *evicted = matches!(error, DscError::Io(error) if error.kind() == std::io::ErrorKind::NotFound);
                    })?.map(std::sync::Arc::new).or_else(|| resource.cache_lease.clone());
                    *candidate = Box::new(selected);
                    continue;
                }
                let Some(installer) = resource.installer.as_ref() else { continue };
                if self.execution_type == ExecutionKind::WhatIf
                    || std::env::var("DSC_RESOURCE_INSTALL_FORBIDDEN").is_ok_and(|value| value == "1") {
                    return Err(DscError::Extension(t!("extensions.install.whatIf", resource = resource.type_name).to_string()));
                }
                if global_settings::get_or_init().resolved().resource_path.restricted.value {
                    return Err(DscError::Extension(t!("extensions.install.restricted").to_string()));
                }
                let extension = context.extensions.iter().find(|extension|
                    extension.type_name == *installer && extension.capabilities.contains(&ExtensionCapability::Install))
                    .ok_or_else(|| DscError::Extension(t!("extensions.install.installerNotFound",
                        installer = installer, resource = resource.type_name).to_string()))?;
                let request = crate::extensions::install::InstallRequest {
                    type_name: resource.type_name.clone(),
                    version: resource.version.clone(),
                    registry: resource.registry.clone().ok_or_else(||
                        DscError::Extension(t!("extensions.install.invalidResult", resource = resource.type_name).to_string()))?,
                    install_context: resource.install_context.clone(),
                };
                let mut installed = extension.install(&request, &context)?;
                if installed.require_adapter != resource.require_adapter {
                    let path = installed.cache_path().ok_or_else(|| DscError::Extension(
                        t!("extensions.install.invalidResult", resource = resource.type_name).to_string()))?;
                    crate::cache::reject_resource(path)?;
                    return Err(DscError::Extension(t!("extensions.install.adapterMismatch",
                        resource = resource.type_name, path = path.display()).to_string()));
                }
                // Publish after any local scan in progress, but not after the provider was invalidated.
                installed.discovery_generation = providers.generation;
                let _run = LOCAL_DISCOVERY_RUN.lock().unwrap();
                let _complete = LOCAL_DISCOVERY_COMPLETE.lock().unwrap();
                if installed.discovery_generation == Some(invalidation_generation()) {
                    let mut local = LOCAL_DISCOVERY.write().unwrap();
                    let local = Arc::make_mut(&mut local);
                    let mut cached = installed.clone();
                    cached.cache_lease = None;
                    if cached.kind == Kind::Adapter {
                        publish_install(&mut local.adapters, cached.clone());
                    }
                    publish_install(&mut local.resources, cached);
                }
                *candidate = Box::new(installed);
            }
        }
        Ok(())
    }

    fn discover_extensions(
        &mut self,
        local: Option<(&mut DiscoveryCache, &mut DiscoveryCache)>,
        required_resources: Option<&[DiscoveryFilter]>,
        matches_resource: fn(&dyn ResourceInvoke, &DiscoveryFilter) -> bool,
        providers: &ProviderDefinitions,
        manifest_cache: &mut Option<Option<ManifestCache>>,
    ) -> Result<(), DscError> {
        let network = local.is_none();
        // Overlapping MCP requests must wait until network results have been published.
        let generation = NETWORK_DISCOVERY_GENERATION.load(Ordering::Acquire);
        let _network_run = network.then(|| {
            trace!(name: "network_discovery_wait", generation, "Acquiring the network discovery lock");
            NETWORK_DISCOVERY_RUN.lock().unwrap()
        });
        let published_generation = NETWORK_DISCOVERY_GENERATION.load(Ordering::Acquire);
        let mut discovery_progress = if network {
            let mut progress = ProgressBar::new(1, self.progress_format)?;
            progress.write_activity(&t!("discovery.commandDiscovery.progressSearching"));
            Some(progress)
        } else {
            None
        };
        let mut progress = ProgressBar::new(1, self.progress_format)?;
        let mut context = Context::new();
        let provider_generation = providers.generation;
        context.extensions = providers.extensions.values().cloned().collect();
        let mut network_resources = DiscoveryCache::new();
        let (resources, mut adapters) = match local {
            Some((resources, adapters)) => (resources, Some(adapters)),
            None => (&mut network_resources, None),
        };
        let mut snapshots = Vec::new();
        let reusable = if network && generation != published_generation
            && self.discovery_mode != ResourceDiscoveryMode::DuringDeployment {
            // Only snapshot reads and publication synchronize with invalidation, not provider calls.
            let published = NETWORK_DISCOVERY.lock().unwrap();
            if provider_generation == Some(invalidation_generation()) {
                published.clone()
            } else {
                BTreeMap::new()
            }
        } else {
            BTreeMap::new()
        };
        for extension in &context.extensions {
            if required_resources.is_some_and(|filters| filters.iter().all(|filter|
                resources.get(filter.resource_type()).is_some_and(|resources|
                    resources.iter().any(|resource| matches_resource(resource.as_ref(), filter))))) {
                break;
            }
            if !extension.capabilities.contains(&ExtensionCapability::Discover) {
                continue;
            }
            let manifest: ExtensionManifest = serde_json::from_value(extension.manifest.clone())
                .map_err(|error| DscError::Manifest(extension.type_name.to_string(), error))?;
            if manifest.discover.as_ref().is_none_or(|discover| discover.network != network) {
                continue;
            }
            // Replay at this provider's position so earlier providers keep precedence.
            if let Some(snapshot) = reusable.get(&extension.type_name)
                && snapshot.generation > generation && snapshot.matches_provider(extension) {
                for manifest in snapshot.manifests.iter() {
                    Self::insert_extension_candidate(resources, manifest);
                }
                continue;
            }
            progress.write_activity(&t!("discovery.commandDiscovery.callingExtension", extension = extension.type_name));
            debug!("{}", t!("discovery.commandDiscovery.callingExtension", extension = extension.type_name));
            let mut discovered_resources = match extension.discover_with_context(&context, manifest_cache) {
                Ok(resources) => resources,
                Err(error) => {
                    warn!("{}", t!("discovery.commandDiscovery.extensionDiscoverFailed", extension = extension.type_name, error = error));
                    if !network {
                        continue;
                    }
                    Vec::new()
                }
            };
            debug!("{}", t!("discovery.commandDiscovery.extensionFoundResources", extension = extension.type_name, count = discovered_resources.len()));
            for manifest in &mut discovered_resources {
                match manifest {
                    ImportedManifest::Resource(resource) => {
                        resource.discovery_generation = provider_generation;
                        trace!("{}", t!("discovery.commandDiscovery.extensionResourceFound", resource = resource.type_name));
                        if let Some(adapters) = adapters.as_deref_mut()
                            && resource.kind == Kind::Adapter && resource.path.is_some() {
                            insert_resource(adapters, Box::new(resource.clone()));
                        }
                    },
                    ImportedManifest::Action(action) => {
                        trace!("{}", t!("discovery.commandDiscovery.actionFound", action = action.type_name, version = action.version));
                    },
                    ImportedManifest::Extension(_) => {},
                }
                Self::insert_extension_candidate(resources, manifest);
            }
            if network {
                snapshots.push(NetworkSnapshot {
                    provider: extension.clone(),
                    manifests: discovered_resources.into(),
                    generation: published_generation + 1,
                });
            }
        }
        if network {
            self.network_resources = network_resources;
            let mut published = NETWORK_DISCOVERY.lock().unwrap();
            if provider_generation == Some(invalidation_generation()) {
                // Queued lookups can still reuse untouched snapshots, but only at their original generation.
                published.retain(|name, snapshot| providers.extensions.get(name)
                    .is_some_and(|extension| snapshot.matches_provider(extension)));
                published.extend(snapshots.into_iter().map(|snapshot| (snapshot.provider.type_name.clone(), snapshot)));
                NETWORK_DISCOVERY_GENERATION.store(published_generation + 1, Ordering::Release);
            }
        }
        progress.write_increment(1);
        if let Some(progress) = &mut discovery_progress {
            progress.write_increment(1);
        }
        Ok(())
    }

    fn insert_extension_candidate(resources: &mut DiscoveryCache, manifest: &ImportedManifest) {
        match manifest {
            ImportedManifest::Resource(resource) => insert_resource(resources, Box::new(resource.clone())),
            ImportedManifest::Action(action) => insert_resource(resources, Box::new(action.clone())),
            ImportedManifest::Extension(_) => (),
        }
    }

    pub(crate) fn find_resource_for_schema(&mut self, filter: &DiscoveryFilter) -> Result<Option<Box<dyn ResourceInvoke>>, DscError> {
        self.discover(&DiscoveryKind::Resource, &TypeNameFilter::default())?;
        let local = local_snapshot();
        for network in [false, true] {
            if network {
                self.discover_extensions(None, Some(std::slice::from_ref(filter)), resource_matches_schema_filter, &local.providers, &mut None)?;
            }
            let resources = if network {
                self.network_resources.get(filter.resource_type())
            } else {
                local.resources.get(filter.resource_type())
            };
            if let Some(resource) = resources.and_then(|resources|
                resources.iter().find(|resource| resource_matches_schema_filter(resource.as_ref(), filter))) {
                return Ok(Some(resource.clone()));
            }
        }

        let adapters = &local.adapters;
        if let Some(adapter) = filter.require_adapter()
            && !adapters.contains_key(adapter) {
            return Err(DscError::AdapterNotFound(adapter.to_string()));
        }
        for adapter in adapters.keys().filter(|adapter|
            filter.require_adapter().is_none_or(|required| required == *adapter)) {
            self.discover_with_adapters(adapters, &TypeNameFilter::default(), &adapter.clone().into())?;
            if let Some(resource) = self.adapted_resources.get(filter.resource_type()).cloned()
                .and_then(|resources| resources.into_iter().find(|resource|
                    resource_matches_schema_filter(resource.as_ref(), filter))) {
                return Ok(Some(resource));
            }
        }
        Ok(None)
    }

    fn discover_registry_resource_adapters(&mut self, filters: &[DiscoveryFilter], local: &LocalDiscovery) -> Result<(), DscError> {
        let mut searched = HashSet::new();
        for filter in filters {
            let Some(resources) = local.resources.get(filter.resource_type()) else { continue };
            if !resources.iter().any(|resource| is_remote_adapted_resource(resource.as_ref())
                && matches_adapter_requirement(resource.as_ref(), filter)) {
                continue;
            }
            let mut adapters: Vec<_> = local.adapters.keys()
                .filter(|adapter| filter.require_adapter().is_none_or(|required| required == *adapter))
                .cloned().collect();
            adapters.sort_by_key(|adapter| !resources.iter().any(|resource|
                resource.as_dsc_resource().and_then(|resource| resource.require_adapter.as_ref()) == Some(adapter)));
            for adapter in adapters {
                if resource_candidates(filter, &local.resources, &self.adapted_resources)
                    .and_then(|resources| resources.into_iter().find(|resource|
                        filter.require_version().is_none_or(|version| version.matches(&resource.version()))
                            && matches_adapter_requirement(resource.as_ref(), filter)))
                    .is_some_and(|resource| !is_remote_adapted_resource(resource.as_ref())) {
                    break;
                }
                if searched.insert(adapter.clone()) {
                    self.discover_with_adapters(&local.adapters, &TypeNameFilter::default(), &adapter.into())?;
                }
            }
        }
        if !searched.is_empty() {
            add_resources_to_lookup_table(&self.adapted_resources);
        }
        Ok(())
    }

    /// Retrieves the resolved resource paths, computing and caching them if
    /// necessary.
    ///
    /// This associated function first checks whether the resource paths have
    /// already been resolved and cached. If they have, it returns the cached
    /// paths immediately.
    ///
    /// When resolving the resource paths, the function retrieves the resolved
    /// DSC settings and:
    ///
    /// 1. If `resourcePath.restricted` is `true`, overrides `PATH` with the
    ///    value of `resourcePath.directories`.
    /// 1. If `resourcePath.restricted` is `false`, ensures that the folder
    ///    containing the DSC executable is included in both the `PATH`
    ///    environment variable and the list of resource path directories.
    ///
    ///    If `resourcePath.appendEnvPath` is `true`, appends the directories
    ///    in `PATH` to the list of resource path directories.
    /// 1. Ensures the set of directories is unique, removing duplicates.
    /// 1. Caches the resolved set of directories and returns them.
    ///
    /// # Returns
    ///
    /// Returns a `Result` containing the list of resolved resource paths if
    /// successful, or a [`DscError`] if an error occurs.
    ///
    /// # Errors
    ///
    /// This function raises errors when:
    ///
    /// - `resourcePath.restricted` is `true` and `resourcePath.directories`
    ///   is an empty list, because DSC won't be able to discover any manifests
    ///   or invoke any commands.
    /// - When the `PATH` environment variable isn't defined or is defined
    ///   incorrectly.
    /// - When joining the directories into a new `PATH` fails, which could
    ///   occur due to invalid paths in `resourcePath.directories` or system
    ///   limitations.
    fn get_resource_paths() -> Result<Vec<PathBuf>, DscError> {
        // Check if the resource paths have already been resolved and cached;
        // if so, return the cached paths immediately to avoid redundant
        // computation and potentially mutating PATH repeatedly.
        if let Ok(resolved_paths) = RESOLVED_RESOURCE_PATHS.read()
            && !resolved_paths.is_empty() {
                return Ok(resolved_paths.clone());
            }
        let mut resolved_paths = RESOLVED_RESOURCE_PATHS.write().unwrap();
        if !resolved_paths.is_empty() {
            return Ok(resolved_paths.clone());
        }

        let ResourcePathResolvedSettings{
            directories,
            restricted,
            append_env_path
        } = &global_settings::get_or_init().resolved().resource_path.clone();
        debug!(
            "Resolved resource path settings: directories = `{}`, restricted = `{}`, append_env_path = `{}`",
            serde_json::to_string(&directories.value).unwrap(),
            restricted.value,
            append_env_path.value
        );

        let mut dirs = directories.value.clone();

        if restricted.value {
            debug!("resourcePath.restricted is true, set by {}", restricted.scope);
            // If the resource path is restricted and directories is empty,
            // raise error - DSC won't be able to invoke or discover any
            // commands.
            if directories.value.is_empty() {
                debug!("resourcePath.directories is empty, set by {}", directories.scope);
                let msg = t!(
                    "discovery.commandDiscovery.restrictedResourcePathEmptyDirectories",
                    restricted_setting = "resourcePath.restricted",
                    directories_setting = "resourcePath.directories"
                ).to_string();
                return Err(DscError::Operation(msg));
            }
            debug!("resourcePath.directories is {}, set by {}", serde_json::to_string(&directories.value).unwrap(), directories.scope);
            // If the directories doesn't include the DSC executable home, warn
            // the user that no built-in manifests or commands will be usable.
            if !dirs_contains_exe_home(&directories.value)? {
                debug!("resourcePath.directories does not include the DSC executable home");
                // Warning for not-included exe home in restricted directories
                warn!("{}", t!(
                    "discovery.commandDiscovery.warnExeHomeNotInRestrictedPath",
                    dirs = serde_json::to_string(&directories.value).unwrap(),
                    exe_home = get_exe_path()?.parent().unwrap_or_else(|| Path::new("")).to_string_lossy(),
                ))
            } else {
                debug!("resourcePath.directories includes the DSC executable home");
            }
            // when using restricted path, intent is to isolate the search of
            // manifests and executables to the restricted path so we replace
            // the PATH with `directories`
            if let Ok(new_path) = env::join_paths(directories.value.clone()) {
                debug!("{}", t!(
                    "discovery.commandDiscovery.updatedPathRestricted",
                    setting = "resourcePath.restricted",
                    value = "true",
                    env = "PATH",
                    new_path = new_path.display(),
                    old_path = env::var_os("PATH").unwrap_or_default().to_string_lossy(),
                ));
                unsafe {
                    env::set_var("PATH", new_path);
                }
            } else {
                return Err(DscError::Operation(t!("discovery.commandDiscovery.failedJoinRestrictedPath").to_string()));
            }
        } else {
            debug!("resourcePath.restricted is false, set by {}", restricted.scope);
            let Some(current_env_path) = env::var_os("PATH") else {
                return Err(DscError::Operation(t!("discovery.commandDiscovery.failedGetEnvPath").to_string()));
            };

            let mut env_paths = env::split_paths(&current_env_path).collect::<Vec<_>>();
            // Add any missing directories to the PATH env var.
            for dir in &dirs {
                if !env_paths.contains(dir) {
                    env_paths.push(dir.clone());
                }
            }
            // if exe home is not already in PATH then add it to env var and the
            // list of searched paths
            if let Some(exe_home) = get_exe_path()?.parent() {
                let exe_home_pb = &exe_home.to_path_buf();
                if env_paths.contains(exe_home_pb) {
                    debug!("{}", t!("discovery.commandDiscovery.exeHomeAlreadyInPath", path = exe_home.to_string_lossy()));
                } else {
                    debug!("{}", t!("discovery.commandDiscovery.addExeHomeToPath", path = exe_home.to_string_lossy()));

                    env_paths.push(exe_home_pb.clone());
                }

                if !dirs.contains(exe_home_pb) {
                    dirs.push(exe_home_pb.clone());
                }
            }

            let Ok(new_path) = env::join_paths(env_paths) else {
                return Err(DscError::Operation(t!("discovery.commandDiscovery.failedJoinEnvPath").to_string()));
            };

            if current_env_path != new_path {
                unsafe {
                    env::set_var("PATH", new_path.clone());
                }
                debug!("{}", t!(
                    "discovery.commandDiscovery.updatedPath",
                    new_path = new_path.to_string_lossy(),
                    old_path = current_env_path.to_string_lossy()
                ));
            }

            // If `append_env_path` is true, append the current PATH to the list
            // of directories to search
            if append_env_path.value {
                debug!("{}", t!("discovery.commandDiscovery.appendingEnvPath"));
                trace!("{}", t!("discovery.commandDiscovery.originalPath", path = current_env_path.to_string_lossy()));
                dirs.append(&mut env::split_paths(&current_env_path).collect::<Vec<_>>());
            }
        }

        // remove duplicate entries
        let mut uniques: HashSet<PathBuf> = HashSet::new();
        dirs.retain(|e|uniques.insert((*e).clone()));
        debug!("Directories to search: {}", serde_json::to_string(&dirs).unwrap());

        if let Ok(final_resource_path) = env::join_paths(dirs.clone()) {
            debug!("{}", t!("discovery.commandDiscovery.usingResourcePath", path = final_resource_path.to_string_lossy()));
        }

        // Cache the resolved resource paths for future use
        *resolved_paths = dirs.clone();

        Ok(dirs)
    }
}

/// Indicates whether the given list of directories contains the DSC
/// executable's home directory.
///
/// # Arguments
///
/// - `dirs` - A reference to a slice of `PathBuf` representing the directories
///   to check.
///
/// # Returns
///
/// A `Result` with the value `true` if the executable's home directory is in
/// the list of directories and `false` otherwise, or a [`DscError`] if an
/// error occurs.
/// 
/// # Errors
/// 
/// This function raises an error when it fails to retrieve the DSC
/// executable's home directory.
fn dirs_contains_exe_home(dirs: &[PathBuf]) -> Result<bool, DscError> {
    if let Some(exe_home) = get_exe_path()?.parent() {
        Ok(dirs.contains(&exe_home.to_path_buf()))
    } else {
        Ok(false)
    }
}

impl Default for CommandDiscovery {
    fn default() -> Self {
        Self::new(ProgressFormat::Default)
    }
}

impl CommandDiscovery {
    fn discover_local(&mut self, kind: &DiscoveryKind, filter: &TypeNameFilter) -> Result<(), DscError> {
        loop {
            // Only resource/action scans and completed installs share this lock.
            let _run = (*kind != DiscoveryKind::Extension).then(|| LOCAL_DISCOVERY_RUN.lock().unwrap());
            let generation = invalidation_generation();
            if self.invalidation_generation != generation {
                self.adapted_resources.clear();
                self.network_resources.clear();
                self.invalidation_generation = generation;
            }
            if *kind != DiscoveryKind::Extension {
                let complete = *LOCAL_DISCOVERY_COMPLETE.lock().unwrap();
                if self.discovery_mode == ResourceDiscoveryMode::PreDeployment && complete
                    && !crate::cache::has_missing_resources(&local_snapshot().resources)?
                    && generation == invalidation_generation() {
                    return Ok(());
                }
                *LOCAL_DISCOVERY_COMPLETE.lock().unwrap() = false;
            }
            if self.scan_local(kind, filter, generation)? {
                return Ok(());
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    fn scan_local(&mut self, kind: &DiscoveryKind, filter: &TypeNameFilter, generation: u64) -> Result<bool, DscError> {
        let scan = NEXT_LOCAL_DISCOVERY_SCAN.fetch_add(1, Ordering::Relaxed);
        info!("{}", t!("discovery.commandDiscovery.discoverResources", kind = kind : {:?}, filter = filter.to_string()));

        debug!("{}", t!("discovery.commandDiscovery.adapterNameFilterForDiscovery", filter = filter));
        let mut progress = ProgressBar::new(1, self.progress_format)?;
        match kind {
            DiscoveryKind::Action => {
                progress.write_activity(t!("discovery.commandDiscovery.actionSearching").to_string().as_str());
                // resources and actions share a single cache and are discovered together
            }
            DiscoveryKind::Extension => {
                progress.write_activity(t!("discovery.commandDiscovery.extensionSearching").to_string().as_str());
            }
            DiscoveryKind::Resource => {
                progress.write_activity(t!("discovery.commandDiscovery.progressSearching").to_string().as_str());
            },
        }

        let mut adapters = DiscoveryCache::new();
        let mut resources = DiscoveryCache::new();
        let mut extensions = DiscoveryExtensionCache::new();
        let lookup_cache = Arc::default();
        let mut manifest_cache = None;

        for path in CommandDiscovery::get_resource_paths()? {
            if path.exists() && path.is_dir() {
                for entry in path.read_dir()? {
                    let entry = entry?;
                    let path = entry.path();
                    let is_file = match entry.file_type() {
                        Ok(file_type) => file_type.is_file() || (file_type.is_symlink() && path.is_file()),
                        Err(error) => {
                            debug!("{}", t!("discovery.commandDiscovery.failedReadEntry", path = path.to_string_lossy(), error = error));
                            continue;
                        }
                    };
                    if is_file {
                        let Some(os_file_name) = path.file_name() else {
                            // skip if not a file
                            continue;
                        };
                        let Some(file_name) = os_file_name.to_str() else {
                            // skip if not a valid file name
                            continue;
                        };
                        let file_name_lowercase = file_name.to_lowercase();
                        if DSC_MANIFEST_LIST_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)) ||
                            (matches!(kind, DiscoveryKind::Action | DiscoveryKind::Resource) &&(DSC_ACTION_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)) || DSC_RESOURCE_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)) || DSC_CONFIG_RESOURCE_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)) || DSC_ADAPTED_RESOURCE_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)) || DSC_EXTENSION_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)))) ||
                            (kind == &DiscoveryKind::Extension && DSC_EXTENSION_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext))) {
                            trace!("{}", t!("discovery.commandDiscovery.foundManifest", path = path.to_string_lossy()));
                            let cache = manifest_cache.get_or_insert_with(ManifestCache::for_discovery);
                            let imported_manifests = match load_scan_manifest(&path, Some(&lookup_cache), cache.as_mut(), *kind == DiscoveryKind::Extension) {
                                Ok(r) => r,
                                Err(e) => {
                                    // At this point we can't determine whether or not the bad manifest contains
                                    // resource that is requested by resource/config operation
                                    // if it is, then "ResouceNotFound" error will be issued later
                                    // and here we just write as warning
                                    warn!("{}", t!("discovery.commandDiscovery.failedLoadManifest", err = e));
                                    continue;
                                },
                            };

                            for imported_manifest in imported_manifests {
                                match imported_manifest {
                                    ImportedManifest::Action(action) => {
                                        trace!("{}", t!("discovery.commandDiscovery.actionFound", action = action.type_name, version = action.version));
                                        insert_resource(&mut resources, Box::new(action));
                                    },
                                    ImportedManifest::Extension(extension) => {
                                        trace!("{}", t!("discovery.commandDiscovery.extensionFound", extension = extension.type_name, version = extension.version));
                                        if extensions.get(&extension.type_name).is_none_or(|existing| extension.version > existing.version) {
                                            extensions.insert(extension.type_name.clone(), extension);
                                        }
                                    },
                                    ImportedManifest::Resource(resource) => {
                                        if let Some(manifest) = &resource.manifest {
                                            if manifest.kind == Some(Kind::Adapter) {
                                                trace!("{}", t!("discovery.commandDiscovery.adapterFound", adapter = resource.type_name, version = resource.version));
                                                insert_resource(&mut adapters, Box::new(resource.clone()));
                                            }
                                            // also make sure to add adapters as a resource as well
                                            trace!("{}", t!("discovery.commandDiscovery.resourceFound", resource = resource.type_name, version = resource.version));
                                            insert_resource(&mut resources, Box::new(resource.clone()));
                                        }
                                        if resource.as_config_resource()?.is_some() {
                                            insert_resource(&mut resources, Box::new(resource.clone()));
                                        }
                                        if resource.require_adapter.is_some() {
                                            trace!("{}", t!("discovery.commandDiscovery.adaptedResourceFound", resource = resource.type_name, version = resource.version));
                                            insert_resource(&mut resources, Box::new(resource));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let providers = ProviderDefinitions { generation: Some(generation), scan, extensions: Arc::new(extensions) };
        let discovery = if *kind == DiscoveryKind::Extension {
            None
        } else {
            self.discover_extensions(Some((&mut resources, &mut adapters)), None, resource_matches_filter, &providers, &mut manifest_cache)?;
            retain_installed_resources(&local_snapshot().resources, &mut resources, &mut adapters, &lookup_cache);
            // Keep installer definitions paired with the candidates discovered using them.
            Some(Arc::new(LocalDiscovery { providers: providers.clone(), resources, adapters }))
        };
        {
            let mut complete = LOCAL_DISCOVERY_COMPLETE.lock().unwrap();
            if generation != invalidation_generation() {
                return Ok(false);
            }
            if let Some(discovery) = discovery {
                *LOCAL_DISCOVERY.write().unwrap() = discovery;
                *complete = *filter == TypeNameFilter::default();
            }
            let mut extensions = EXTENSIONS.write().unwrap();
            if extensions.scan < scan {
                *extensions = providers;
            }
        }
        if let Some(Some(cache)) = manifest_cache {
            cache.finish();
        }
        progress.write_increment(1);
        Ok(true)
    }

    fn discover_with_adapters(
        &mut self,
        adapters: &DiscoveryCache,
        name_filter: &TypeNameFilter,
        adapter_filter: &TypeNameFilter
    ) -> Result<(), DscError> {
        if adapters.is_empty() {
            return Ok(());
        }

        debug!("{}", t!("discovery.commandDiscovery.adapterNameFilter", filter = adapter_filter));

        debug!("{}", t!("discovery.commandDiscovery.resourceNameFilter", filter = name_filter));

        let total_adapters = adapters
            .values()
            .map(|list| list.len() as u64)
            .sum();
        let mut progress = ProgressBar::new(total_adapters, self.progress_format)?;
        progress.write_activity("Searching for adapted resources");

        let mut adapted_resources = DiscoveryCache::new();

        let mut found_adapter: bool = false;
        for (adapter_name, adapters) in adapters {
            for adapter in adapters {
                if !adapter_filter.is_match(adapter_name) {
                    progress.write_increment(1);
                    continue;
                }

                found_adapter = true;
                let mut adapter_progress = ProgressBar::new(1, self.progress_format)?;
                adapter_progress.write_activity(format!("Enumerating resources for adapter '{adapter_name}'").as_str());
                let Some(adapter) = adapter.as_dsc_resource() else {
                    return Err(DscError::AdapterNotFound(adapter_name.to_string()));
                };
                let Some(manifest) = &adapter.manifest else {
                    return Err(DscError::MissingManifest(adapter_name.to_string()));
                };

                let mut adapter_resources_count = 0;
                // invoke the list command
                if let Some(list_command) = &manifest.adapter.clone().unwrap().list {
                    let cache_lease = crate::cache::use_resource(adapter.cache_path())?.map(std::sync::Arc::new);
                    match invoke_command(&list_command.executable, list_command.args.clone(), None, adapter.directory.as_deref(), None, manifest.exit_codes.as_ref()) {
                        Ok((0, stdout, _)) => {
                            for line in stdout.lines() {
                                match serde_json::from_str::<DscResource>(line) {
                                    Result::Ok(mut resource) => {
                                        if resource.require_adapter.is_none() {
                                            warn!("{}", DscError::MissingRequires(adapter_name.to_string(), resource.type_name.to_string()).to_string());
                                            continue;
                                        }

                                        if name_filter.is_match(&resource.type_name) {
                                            resource.cache_lease = cache_lease.clone();
                                            resource.discovery_generation = adapter.discovery_generation;
                                            insert_resource(&mut adapted_resources, Box::new(resource));
                                            adapter_resources_count += 1;
                                        }
                                    },
                                    Result::Err(err) => {
                                        warn!("{}", t!("discovery.commandDiscovery.failedParseResource", line = line, err = err));
                                    }
                                }
                            }
                        },
                        Ok((exit_code, _, stderr)) => {
                            // in case of failure, log and continue
                            warn!("{}", t!("discovery.commandDiscovery.adapterListFailed", exit_code = exit_code, stderr = stderr));
                        },
                        Err(e) => {
                            // In case of error, log and continue
                            warn!("{e}");
                        },
                    }
                }

                adapter_progress.write_increment(1);
                drop(adapter_progress);
                progress.write_increment(1);
                debug!("{}", t!("discovery.commandDiscovery.adapterListedResources", adapter = adapter_name, count = adapter_resources_count));
            }
        }

        if !found_adapter {
            return Err(DscError::AdapterNotFound(adapter_filter.to_string()));
        }

        let cached = &mut self.adapted_resources;
        for (resource_name, listed) in adapted_resources {
            let versions = cached.entry(resource_name).or_default();
            versions.retain(|previous| !listed.iter().any(|resource|
                previous.as_dsc_resource().and_then(|resource| resource.require_adapter.as_ref())
                    == resource.as_dsc_resource().and_then(|resource| resource.require_adapter.as_ref())));
            versions.extend(listed);
            versions.sort_by_key(|resource| std::cmp::Reverse(resource.version()));
        }

        Ok(())
    }
}

impl ResourceDiscovery for CommandDiscovery {
    fn discover(&mut self, kind: &DiscoveryKind, filter: &TypeNameFilter) -> Result<(), DscError> {
        self.discover_local(kind, filter)
    }

    fn discover_adapted_resources(
        &mut self,
        name_filter: &TypeNameFilter,
        adapter_filter: &TypeNameFilter
    ) -> Result<(), DscError> {
        self.discover(&DiscoveryKind::Resource, &TypeNameFilter::default())?;
        self.discover_with_adapters(&local_snapshot().adapters, name_filter, adapter_filter)
    }

    fn list_available(
        &mut self,
        kind: &DiscoveryKind,
        type_name_filter: &TypeNameFilter,
        adapter_name_filter: Option<&TypeNameFilter>
    ) -> Result<DiscoveryManifestCache, DscError> {
        let mut resources = DiscoveryManifestCache::new();
        match *kind {
            DiscoveryKind::Action => {
                self.discover(kind, type_name_filter)?;
                let local = local_snapshot();
                self.discover_extensions(None, None, resource_matches_filter, &local.providers, &mut None)?;
                for (action_name, actions_vec) in local.resources.iter().chain(&self.network_resources) {
                    if !type_name_filter.is_match(action_name) {
                        continue;
                    }
                    let mut imported_manifests = Vec::new();
                    for action in actions_vec {
                        if let Some(action) = action.as_action()
                            && type_name_filter.is_match(&action.type_name) {
                            imported_manifests.push(ImportedManifest::Action(action.clone()));
                        }
                    }
                    resources.entry(action_name.clone()).or_default().extend(imported_manifests);
                }
            }
            DiscoveryKind::Extension => {
                self.discover(kind, type_name_filter)?;
                for (extension_name, extension) in self.get_extensions() {
                    if type_name_filter.is_match(&extension_name) {
                        resources.insert(extension_name, vec![ImportedManifest::Extension(extension)]);
                    }
                }
            }
            DiscoveryKind::Resource => {
                if let Some(adapter_name_filter) = adapter_name_filter {
                    self.discover(kind, &TypeNameFilter::default())?;
                    let local = local_snapshot();
                    let has_matching_adapter = local.adapters.keys().any(|adapter| adapter_name_filter.is_match(adapter));
                    if has_matching_adapter {
                        self.discover_with_adapters(&local.adapters, type_name_filter, adapter_name_filter)?;
                    }
                    self.discover_extensions(None, None, resource_matches_filter, &local.providers, &mut None)?;
                    let remote_resources: Vec<_> = local.resources.values()
                        .chain(self.network_resources.values()).flatten()
                        .filter(|resource| is_remote_adapted_resource(resource.as_ref()))
                        .filter_map(|resource| resource.as_dsc_resource().cloned())
                        .filter(|resource| type_name_filter.is_match(&resource.type_name)
                            && resource.require_adapter.as_ref().is_some_and(|adapter| adapter_name_filter.is_match(adapter)))
                        .collect();
                    if remote_resources.is_empty() && !has_matching_adapter && !local.adapters.is_empty() {
                        return Err(DscError::AdapterNotFound(adapter_name_filter.to_string()));
                    }

                    // add/update found adapted resources to the lookup_table
                    let adapted_resources = self.adapted_resources.clone();
                    add_resources_to_lookup_table(&adapted_resources);

                    for (adapted_name, adapted_vec) in &adapted_resources {
                        let mut imported_manifests = Vec::new();
                        for adapted in adapted_vec {
                            if let Some(resource) = adapted.as_dsc_resource()
                                && type_name_filter.is_match(&resource.type_name)
                                && resource.require_adapter.as_ref().is_some_and(|adapter| adapter_name_filter.is_match(adapter)) {
                                imported_manifests.push(ImportedManifest::Resource(resource.clone()));
                            }
                        }
                        resources.insert(adapted_name.clone(), imported_manifests);
                    }
                    for resource in remote_resources {
                        resources.entry(resource.type_name.clone()).or_default()
                            .push(ImportedManifest::Resource(resource));
                    }
                } else {
                    self.discover(kind, type_name_filter)?;
                    let local = local_snapshot();
                    self.discover_extensions(None, None, resource_matches_filter, &local.providers, &mut None)?;
                    for (resource_name, resources_vec) in local.resources.iter().chain(&self.network_resources) {
                        if !type_name_filter.is_match(resource_name) {
                            continue;
                        }
                        let mut imported_manifests = Vec::new();
                        for r in resources_vec {
                            if let Some(resource) = r.as_dsc_resource()
                                && type_name_filter.is_match(&resource.type_name) {
                                imported_manifests.push(ImportedManifest::Resource(resource.clone()));
                            }
                        }
                        resources.entry(resource_name.clone()).or_default().extend(imported_manifests);
                    }
                    for (adapter_name, adapter_vec) in &local.adapters {
                        if !type_name_filter.is_match(adapter_name) {
                            continue;
                        }
                        let mut imported_manifests = Vec::new();
                        for r in adapter_vec {
                            if let Some(resource) = r.as_dsc_resource()
                                && type_name_filter.is_match(&resource.type_name) {
                                imported_manifests.push(ImportedManifest::Resource(resource.clone()));
                            }
                        }
                        resources.entry(adapter_name.clone()).or_default().extend(imported_manifests);
                    }
                }
            },
        }

        Ok(resources)
    }

    fn find(&mut self, required_resource_types: &[DiscoveryFilter]) -> Result<DiscoveryCache, DscError> {
        let mut evicted = false;
        let result = self.find_once(required_resource_types, &mut evicted);
        if evicted {
            self.adapted_resources.clear();
            return self.find_once(required_resource_types, &mut false);
        }
        result
    }

    fn extensions(&mut self) -> Result<DiscoveryExtensionCache, DscError> {
        {
            let extensions = EXTENSIONS.read().unwrap();
            if extensions.generation == Some(invalidation_generation()) {
                return Ok(extensions.extensions.as_ref().clone());
            }
        }
        self.discover(&DiscoveryKind::Extension, &TypeNameFilter::default())?;
        Ok(self.get_extensions())
    }

    fn set_discovery_mode(&mut self, mode: &ResourceDiscoveryMode) {
        self.discovery_mode = mode.clone();
    }
}

impl CommandDiscovery {
    fn find_once(&mut self, required_resource_types: &[DiscoveryFilter], evicted: &mut bool) -> Result<DiscoveryCache, DscError> {
        debug!("{}", t!("discovery.commandDiscovery.searchingForResources", resources = required_resource_types : {:?}));
        if self.discovery_mode == ResourceDiscoveryMode::DuringDeployment {
            self.adapted_resources.clear();
        }
        self.discover(&DiscoveryKind::Resource, &TypeNameFilter::default())?;
        let local = local_snapshot();
        self.discover_registry_resource_adapters(required_resource_types, &local)?;
        let mut found_resources = DiscoveryCache::new();
        let mut required_resources = HashMap::<DiscoveryFilter, bool>::new();
        for filter in required_resource_types {
            required_resources.insert(filter.clone(), false);
        }

        for filter in required_resource_types {
            if let Some(resource) = resource_candidates(filter, &local.resources, &self.adapted_resources) {
                filter_resources(&mut found_resources, &mut required_resources, &resource, filter);
            }
            if required_resources.values().all(|&v| v) {
                break;
            }
        }
        debug!("{}", t!("discovery.commandDiscovery.foundNonAdapterResources", count = found_resources.len()));

        if required_resources.values().all(|&v| v) {
            let providers = local.providers.clone();
            drop(local);
            self.install_resources(&mut found_resources, &providers, evicted)?;
            return Ok(found_resources);
        }

        // Determine which still-unsatisfied filters actually require adapter discovery.
        //
        // If a filter's resource type is already known to native discovery (present in
        // the local candidates) and the user did not pin an adapter via `requireAdapter`,
        // then any unsatisfied state is necessarily a version-requirement mismatch
        let adapter_filter_candidates: Vec<&DiscoveryFilter> = required_resource_types
            .iter()
            .filter(|filter| {
                if required_resources.get(*filter).copied().unwrap_or(false) {
                    return false;
                }
                if filter.require_adapter().is_some() {
                    return true;
                }
                let type_known_natively = local.resources.contains_key(filter.resource_type())
                    || local.adapters.contains_key(filter.resource_type());
                if type_known_natively {
                    let required_version = filter.require_version()
                        .map_or_else(|| "*".to_string(), std::string::ToString::to_string);
                    debug!(
                        "{}",
                        t!("discovery.commandDiscovery.skipAdapterSearchForNativeType",
                            resource = filter.resource_type(),
                            required_version = required_version)
                    );
                    return false;
                }
                true
            })
            .collect();

        let mut adapters: Vec<FullyQualifiedTypeName> = if adapter_filter_candidates.is_empty() {
            Vec::new()
        } else {
            local.adapters.keys().cloned().collect()
        };
        // sort the adapters by ones specified in the required resources first

        for filter in &adapter_filter_candidates {
            if let Some(required_adapter) = filter.require_adapter() {
                if !adapters.contains(required_adapter) {
                    continue;
                }
                // otherwise insert at the front of the list
                adapters.retain(|a| a != required_adapter);
                adapters.insert(0, required_adapter.clone());
            }
        }

        for adapter_name in &adapters {
            self.discover_with_adapters(&local.adapters, &TypeNameFilter::default(), &adapter_name.clone().into())?;
            add_resources_to_lookup_table(&self.adapted_resources);
            for filter in &adapter_filter_candidates {
                if let Some(adapted_resources) = self.adapted_resources.get(filter.resource_type()) {
                    filter_resources(&mut found_resources, &mut required_resources, adapted_resources, filter);
                }
                if adapter_filter_candidates.iter().all(|f| required_resources.get(*f).copied().unwrap_or(false)) {
                    break;
                }
            }
            if adapter_filter_candidates.iter().all(|f| required_resources.get(*f).copied().unwrap_or(false)) {
                break;
            }
        }

        let missing_resources: Vec<_> = required_resource_types.iter()
            .filter(|filter| !required_resources.get(*filter).copied().unwrap_or(false))
            .cloned().collect();
        if !missing_resources.is_empty() {
            self.discover_extensions(None, Some(&missing_resources), resource_matches_filter, &local.providers, &mut None)?;
            for filter in &missing_resources {
                if let Some(resources) = self.network_resources.get(filter.resource_type()) {
                    filter_resources(&mut found_resources, &mut required_resources, resources, filter);
                }
                if !required_resources.get(filter).copied().unwrap_or(false)
                    && let Some(adapter) = filter.require_adapter()
                    && !local.adapters.contains_key(adapter) {
                    return Err(DscError::AdapterNotFound(adapter.to_string()));
                }
            }
        }

        let providers = local.providers.clone();
        drop(local);
        self.install_resources(&mut found_resources, &providers, evicted)?;
        Ok(found_resources)
    }
}

fn is_remote_adapted_resource(resource: &dyn ResourceInvoke) -> bool {
    resource.as_dsc_resource().is_some_and(|resource|
        resource.require_adapter.is_some() && resource.path.is_none()
            && resource.registry.as_deref().is_some_and(|registry| registry != "local"))
}

fn resource_matches_filter(resource: &dyn ResourceInvoke, filter: &DiscoveryFilter) -> bool {
    filter.require_version().is_none_or(|version| version.matches(&resource.version()))
        && matches_adapter_requirement(resource, filter)
}

fn resource_matches_schema_filter(resource: &dyn ResourceInvoke, filter: &DiscoveryFilter) -> bool {
    resource_matches_filter(resource, filter)
        && resource.as_dsc_resource().is_none_or(|resource|
            resource.registry.as_deref().is_none_or(|registry| registry == "local")
                || resource.path.is_some()
                || resource.manifest.as_ref().and_then(|manifest| manifest.schema.as_ref())
                    .is_some_and(|schema| matches!(schema, SchemaKind::Embedded(_)))
                || resource.adapted_manifest.is_some())
}

fn resource_candidates(filter: &DiscoveryFilter, local_resources: &DiscoveryCache, adapted_resources: &DiscoveryCache) -> Option<Vec<Box<dyn ResourceInvoke>>> {
    let mut resources = local_resources.get(filter.resource_type())?.clone();
    if resources.iter().any(|resource| is_remote_adapted_resource(resource.as_ref())) {
        if let Some(adapted) = adapted_resources.get(filter.resource_type()) {
            resources.extend(adapted.iter().cloned());
        }
        resources.sort_by(|left, right|
            right.version().cmp(&left.version()).then_with(||
                is_remote_adapted_resource(left.as_ref()).cmp(&is_remote_adapted_resource(right.as_ref()))));
    }
    Some(resources)
}

fn filter_resources(found_resources: &mut DiscoveryCache, required_resources: &mut HashMap<DiscoveryFilter, bool>, resources: &[Box<dyn ResourceInvoke>], filter: &DiscoveryFilter) {
    for resource in resources {
        if let Some(required_version) = filter.require_version() {
            if required_version.matches(&resource.version()) && matches_adapter_requirement(resource.as_ref(), filter) {
                found_resources.entry(filter.resource_type().clone()).or_default().push(resource.clone());
                required_resources.insert(filter.clone(), true);
                debug!("{}", t!("discovery.commandDiscovery.foundResourceWithVersion", resource = resource.type_name(), version = resource.version()));
                break;
            }
        } else if matches_adapter_requirement(resource.as_ref(), filter) {
            found_resources.entry(filter.resource_type().clone()).or_default().push(resource.clone());
            required_resources.insert(filter.clone(), true);
            break;
        }
        if required_resources.values().all(|&v| v) {
            return;
        }
    }
}

fn insert_resource(resources: &mut DiscoveryCache, resource: Box<dyn ResourceInvoke>) {
    if let Some(resource_versions) = resources.get_mut(&resource.type_name()) {
        let needs_install = |candidate: &dyn ResourceInvoke| candidate.as_dsc_resource().is_some_and(|resource|
            resource.cache_path().is_none()
                && (resource.installer.is_some() || resource.registry.as_deref().is_some_and(|registry| registry != "local")));
        let version = resource.version();
        let available = !needs_install(resource.as_ref());
        // Keep discovery order within each version, except that ready candidates precede registry placeholders.
        let insert_index = resource_versions.iter().position(|candidate| {
            let candidate_version = candidate.version();
            candidate_version < version
                || (candidate_version == version && available && needs_install(candidate.as_ref()))
        }).unwrap_or(resource_versions.len());
        resource_versions.insert(insert_index, resource);
    } else {
        resources.insert(resource.type_name().clone(), vec![resource]);
    }
}

fn publish_install(resources: &mut DiscoveryCache, installed: DscResource) {
    // The scan may already have found the newly installed manifest.
    if let Some(path) = installed.cache_path()
        && let Some(existing) = resources.get_mut(&installed.type_name).and_then(|versions|
            versions.iter_mut().find(|candidate| candidate.as_dsc_resource().is_some_and(|resource|
                resource.version == installed.version && resource.cache_path() == Some(path)))) {
        *existing = Box::new(installed);
    } else {
        insert_resource(resources, Box::new(installed));
    }
}

fn retain_installed_resources(previous: &DiscoveryCache, resources: &mut DiscoveryCache, adapters: &mut DiscoveryCache, lookup_cache: &Arc<LookupCache>) {
    if global_settings::get_or_init().resolved().resource_path.restricted.value {
        return;
    }
    for previous in previous.values().flatten().filter_map(|resource| resource.as_dsc_resource()) {
        let Some(path) = &previous.cache_manifest else { continue };
        if resources.get(&previous.type_name).is_some_and(|versions| versions.iter().any(|candidate|
            candidate.as_dsc_resource().is_some_and(|resource|
                resource.version == previous.version && resource.cache_manifest.as_ref() == Some(path)))) {
            continue;
        }
        let result = (|| -> Result<_, DscError> {
            let Some(_lease) = crate::cache::protect_discovered_resource(path)? else { return Ok(None) };
            Ok(load_discovery_manifest(path, Some(lookup_cache), None)?.into_iter().find_map(|manifest| match manifest {
                ImportedManifest::Resource(mut resource) if resource.type_name == previous.type_name
                    && resource.version == previous.version && resource.require_adapter == previous.require_adapter => {
                    resource.registry.clone_from(&previous.registry);
                    Some(resource)
                },
                _ => None,
            }))
        })();
        match result {
            Ok(Some(resource)) => {
                if resource.kind == Kind::Adapter {
                    publish_install(adapters, resource.clone());
                }
                publish_install(resources, resource);
            },
            Ok(None) => (),
            Err(DscError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => warn!("{}", t!("cache.invalidEntry", path = path.display(), error = error)),
        }
    }
}

fn evaluate_condition(condition: Option<&str>, lookup_cache: Option<&Arc<LookupCache>>) -> Result<bool, DscError> {
    if let Some(cond) = condition {
        let mut statement = Statement::new()?;
        let mut context = Context::new();
        context.executable_lookup_cache = lookup_cache.cloned();
        let result = statement.parse_and_execute(cond, &context)?;
        if let Some(bool_result) = result.as_bool() {
            return Ok(bool_result);
        }
        return Err(DscError::Validation(t!("discovery.commandDiscovery.conditionNotBoolean", condition = cond).to_string()));
    }
    Ok(true)
}

/// Validate a registry resource definition without evaluating conditions or resolving commands.
///
/// # Errors
/// Returns an error when the definition does not satisfy the supported manifest contract.
pub fn load_registry_resource_manifest(content: &Value) -> Result<DscResource, DscError> {
    if let Ok(manifest) = serde_json::from_value::<AdaptedDscResourceManifest>(content.clone()) {
        if !AdaptedDscResourceManifest::is_recognized_schema_uri(&manifest.schema_version)
            && !AdaptedDscResourceManifest::is_deprecated_schema_uri(&manifest.schema_version) {
            return Err(DscError::InvalidManifest(t!("discovery.commandDiscovery.invalidRegistryResourceSchema").to_string()));
        }
        return import_adapted_resource_manifest(None, &manifest, false);
    }
    let manifest: ResourceManifest = serde_json::from_value(content.clone())?;
    if !ResourceManifest::is_recognized_schema_uri(&manifest.schema_version) {
        return Err(DscError::InvalidManifest(t!("discovery.commandDiscovery.invalidRegistryResourceSchema").to_string()));
    }
    // Remote definitions are metadata: never evaluate conditions or resolve executable paths.
    load_resource_manifest(None, &manifest, false)
}

/// Loads a manifest from the given content and returns a vector of `ImportedManifest`.
///
/// # Arguments
///
/// * `content` - The content of the manifest file as a string.
///
/// # Returns
///
/// * `Vec<ImportedManifest>` if the manifest was loaded successfully.
///
/// # Errors
/// * Returns a `DscError` if the manifest could not be loaded or parsed.
pub fn load_manifest_content(content: &Value) -> Result<Vec<ImportedManifest>, DscError> {
    load_manifest_content_with_cache(content, None)
}

pub(crate) fn load_manifest_content_with_cache(content: &Value, lookup_cache: Option<&Arc<LookupCache>>) -> Result<Vec<ImportedManifest>, DscError> {
    if content.get("manifest").is_some() {
        let config_resource: crate::dscresources::config_resource::ConfigResource = serde_json::from_value(content.clone())?;
        return Ok(vec![ImportedManifest::Resource(config_resource.load(None)?)]);
    }
    if let Ok(action) = serde_json::from_value::<ActionManifest>(content.clone()) {
        if !evaluate_condition(action.condition.as_deref(), lookup_cache)? {
            debug!("{}", t!("discovery.commandDiscovery.conditionNotMetManifestContent", condition = action.condition.unwrap_or_default(), resource = action.type_name));
            return Ok(vec![]);
        }
        let action = load_action_manifest(None, &action)?;
        return Ok(vec![ImportedManifest::Action(action)]);
    } else if let Ok(resource) = serde_json::from_value::<AdaptedDscResourceManifest>(content.clone()) {
        if !evaluate_condition(resource.condition.as_deref(), lookup_cache)? {
            debug!("{}", t!("discovery.commandDiscovery.conditionNotMetManifestContent", condition = resource.condition.unwrap_or_default(), resource = resource.type_name));
            return Ok(vec![]);
        }
        let resource = load_adapted_resource_manifest(None, &resource)?;
        return Ok(vec![ImportedManifest::Resource(resource)]);
    } else if let Ok(resource) = serde_json::from_value::<ResourceManifest>(content.clone()) {
        if !evaluate_condition(resource.condition.as_deref(), lookup_cache)? {
            debug!("{}", t!("discovery.commandDiscovery.conditionNotMetManifestContent", condition = resource.condition.unwrap_or_default(), resource = resource.resource_type));
            return Ok(vec![]);
        }
        let resource = load_resource_manifest(None, &resource, true)?;
        return Ok(vec![ImportedManifest::Resource(resource)]);
    } else if let Ok(extension) = serde_json::from_value::<ExtensionManifest>(content.clone()) {
        if !evaluate_condition(extension.condition.as_deref(), lookup_cache)? {
            debug!("{}", t!("discovery.commandDiscovery.conditionNotMetManifestContent", condition = extension.condition.unwrap_or_default(), resource = extension.r#type));
            return Ok(vec![]);
        }
        let extension = load_extension_manifest(None, &extension)?;
        return Ok(vec![ImportedManifest::Extension(extension)]);
    } else if let Ok(manifest_list) = serde_json::from_value::<ManifestList>(content.clone()) {
        let mut resources: Vec<ImportedManifest> = vec![];
        if let Some(actions) = manifest_list.actions {
            for action_manifest in actions {
                if !evaluate_condition(action_manifest.condition.as_deref(), lookup_cache)? {
                    debug!("{}", t!("discovery.commandDiscovery.conditionNotMetManifestContent", condition = action_manifest.condition.unwrap_or_default(), resource = action_manifest.type_name));
                    continue;
                }
                let action = load_action_manifest(None, &action_manifest)?;
                resources.push(ImportedManifest::Action(action));
            }
        }
        if let Some(adapted_resources) = manifest_list.adapted_resources {
            for adapted_resource in adapted_resources {
                if !evaluate_condition(adapted_resource.condition.as_deref(), lookup_cache)? {
                    debug!("{}", t!("discovery.commandDiscovery.conditionNotMetManifestContent", condition = adapted_resource.condition.unwrap_or_default(), resource = adapted_resource.type_name));
                    continue;
                }
                let resource = load_adapted_resource_manifest(None, &adapted_resource)?;
                resources.push(ImportedManifest::Resource(resource));
            }
        }
        if let Some(resource_manifests) = manifest_list.resources {
            for resource_manifest in resource_manifests {
                if !evaluate_condition(resource_manifest.condition.as_deref(), lookup_cache)? {
                    debug!("{}", t!("discovery.commandDiscovery.conditionNotMetManifestContent", condition = resource_manifest.condition.unwrap_or_default(), resource = resource_manifest.resource_type));
                    continue;
                }
                let resource = load_resource_manifest(None, &resource_manifest, true)?;
                resources.push(ImportedManifest::Resource(resource));
            }
        }
        if let Some(extension_manifests) = manifest_list.extensions {
            for extension_manifest in extension_manifests {
                if !evaluate_condition(extension_manifest.condition.as_deref(), lookup_cache)? {
                    debug!("{}", t!("discovery.commandDiscovery.conditionNotMetManifestContent", condition = extension_manifest.condition.unwrap_or_default(), resource = extension_manifest.r#type));
                    continue;
                }
                let extension = load_extension_manifest(None, &extension_manifest)?;
                resources.push(ImportedManifest::Extension(extension));
            }
        }
        return Ok(resources);
    }
    Err(DscError::InvalidManifest(t!("discovery.commandDiscovery.invalidManifestContent").to_string()))
}

/// Loads a manifest from the given path and returns a vector of `ImportedManifest`.
///
/// # Arguments
///
/// * `path` - The path to the manifest file.
///
/// # Returns
///
/// * `Vec<ImportedManifest>` if the manifest was loaded successfully.
///
/// # Errors
///
/// * Returns a `DscError` if the manifest could not be loaded or parsed.
pub fn load_manifest(path: &Path) -> Result<Vec<ImportedManifest>, DscError> {
    load_manifest_with_cache(path, None)
}

pub(crate) fn load_manifest_with_cache(path: &Path, lookup_cache: Option<&Arc<LookupCache>>) -> Result<Vec<ImportedManifest>, DscError> {
    load_discovery_manifest(path, lookup_cache, None)
}

pub(crate) fn load_discovery_manifest(
    path: &Path, lookup_cache: Option<&Arc<LookupCache>>, cache: Option<&mut ManifestCache>,
) -> Result<Vec<ImportedManifest>, DscError> {
    load_scan_manifest(path, lookup_cache, cache, false)
}

fn load_scan_manifest(
    path: &Path, lookup_cache: Option<&Arc<LookupCache>>, cache: Option<&mut ManifestCache>, extensions_only: bool,
) -> Result<Vec<ImportedManifest>, DscError> {
    let generation = invalidation_generation();
    let installed = crate::cache::is_resource_path(path);
    let mut manifests = load_manifest_file(path, lookup_cache, if installed { None } else { cache }, extensions_only)?;
    for manifest in &mut manifests {
        if let ImportedManifest::Resource(resource) = manifest {
            resource.discovery_generation = Some(generation);
            if installed {
                resource.cache_manifest = Some(path.to_path_buf());
            }
        }
    }
    Ok(manifests)
}

fn parse_manifest<T: DeserializeOwned + Serialize>(
    path: &Path,
    cache: Option<&mut ManifestCache>,
    invalid: impl FnOnce(DscError) -> DscError,
    cacheable: impl Fn(&T) -> bool,
) -> Result<T, DscError> {
    let parse = || {
        let contents = read_to_string(path)?;
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")) {
            serde_json::from_str(&contents).map_err(|error| invalid(error.into()))
        } else {
            serde_yaml::from_str(&contents).map_err(|error| invalid(error.into()))
        }
    };
    match cache {
        Some(cache) => cache.parse(path, cacheable, parse),
        None => parse(),
    }
}

fn is_file_backed(manifest: &AdaptedDscResourceManifest) -> bool {
    matches!(manifest.path_or_content, AdaptedPathOrContent::Path(_))
}

fn load_manifest_file(
    path: &Path, lookup_cache: Option<&Arc<LookupCache>>, cache: Option<&mut ManifestCache>, extensions_only: bool,
) -> Result<Vec<ImportedManifest>, DscError> {
    let Some(file_name_lowercase) = path.file_name().and_then(OsStr::to_str).map(|s| s.to_lowercase()) else {
        return Err(DscError::InvalidManifest(t!("discovery.commandDiscovery.invalidManifestFileName", path = path.to_string_lossy()).to_string()));
    };
    if DSC_CONFIG_RESOURCE_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)) {
        // Configuration definitions may contain literal secure parameter values.
        let config_resource: crate::dscresources::config_resource::ConfigResource = parse_manifest(path, None, std::convert::identity, |_| false)?;
        return Ok(vec![ImportedManifest::Resource(config_resource.load(Some(path))?)]);
    }
    if DSC_ACTION_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)) {
        let action: ActionManifest = parse_manifest(path, cache, |err| DscError::InvalidManifest(
            t!("discovery.commandDiscovery.invalidActionManifest", action = path.to_string_lossy(), err = err).to_string()), |_| true)?;
        if !evaluate_condition(action.condition.as_deref(), lookup_cache)? {
            debug!("{}", t!("discovery.commandDiscovery.conditionNotMet", path = path.to_string_lossy(), condition = action.condition.unwrap_or_default(), resource = action.type_name));
            return Ok(vec![]);
        }
        let action = load_action_manifest(Some(path), &action)?;
        return Ok(vec![ImportedManifest::Action(action)]);
    }
    if DSC_ADAPTED_RESOURCE_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)) {
        let resource: AdaptedDscResourceManifest = parse_manifest(path, cache, |err| DscError::InvalidManifest(
            t!("discovery.commandDiscovery.invalidAdaptedResourceManifest", resource = path.to_string_lossy(), err = err).to_string()), is_file_backed)?;
        if !evaluate_condition(resource.condition.as_deref(), lookup_cache)? {
            debug!("{}", t!("discovery.commandDiscovery.conditionNotMet", path = path.to_string_lossy(), condition = resource.condition.unwrap_or_default(), resource = resource.type_name));
            return Ok(vec![]);
        }
        let resource = load_adapted_resource_manifest(Some(path), &resource)?;
        return Ok(vec![ImportedManifest::Resource(resource)]);
    }
    if DSC_RESOURCE_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)) {
        let manifest: ResourceManifest = parse_manifest(path, cache, |err| DscError::InvalidManifest(
            t!("discovery.commandDiscovery.invalidResourceManifest", resource = path.to_string_lossy(), err = err).to_string()), |_| true)?;
        if !evaluate_condition(manifest.condition.as_deref(), lookup_cache)? {
            debug!("{}", t!("discovery.commandDiscovery.conditionNotMet", path = path.to_string_lossy(), condition = manifest.condition.unwrap_or_default(), resource = manifest.resource_type));
            return Ok(vec![]);
        }
        let resource = load_resource_manifest(Some(path), &manifest, true)?;
        return Ok(vec![ImportedManifest::Resource(resource)]);
    }
    if DSC_EXTENSION_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)) {
        let manifest: ExtensionManifest = parse_manifest(path, cache, |err| DscError::InvalidManifest(
            t!("discovery.commandDiscovery.invalidExtensionManifest", resource = path.to_string_lossy(), err = err).to_string()), |_| true)?;
        if !evaluate_condition(manifest.condition.as_deref(), lookup_cache)? {
                debug!("{}", t!("discovery.commandDiscovery.conditionNotMet", path = path.to_string_lossy(), condition = manifest.condition.unwrap_or_default(), resource = manifest.r#type));
                return Ok(vec![]);
        }
        let extension = load_extension_manifest(Some(path), &manifest)?;
        return Ok(vec![ImportedManifest::Extension(extension)]);
    }
    if DSC_MANIFEST_LIST_EXTENSIONS.iter().any(|ext| file_name_lowercase.ends_with(ext)) {
        let mut resources: Vec<ImportedManifest> = vec![];
        let manifest_list: ManifestList = parse_manifest(path, cache, |err| DscError::InvalidManifest(
            t!("discovery.commandDiscovery.invalidManifestList", resource = path.to_string_lossy(), err = err).to_string()),
            |list: &ManifestList| list.adapted_resources.iter().flatten().all(is_file_backed))?;
        if !extensions_only && let Some(actions) = &manifest_list.actions {
            for action in actions {
                if !evaluate_condition(action.condition.as_deref(), lookup_cache)? {
                    debug!("{}", t!("discovery.commandDiscovery.conditionNotMet", path = path.to_string_lossy(), condition = action.condition.as_ref() : {:?}, resource = action.type_name));
                    continue;
                }
                let action = load_action_manifest(Some(path), action)?;
                resources.push(ImportedManifest::Action(action));
            }
        }
        if !extensions_only && let Some(adapted_resources) = &manifest_list.adapted_resources {
            for resource in adapted_resources {
                if !evaluate_condition(resource.condition.as_deref(), lookup_cache)? {
                    debug!("{}", t!("discovery.commandDiscovery.conditionNotMet", path = path.to_string_lossy(), condition = resource.condition.as_ref() : {:?}, resource = resource.type_name));
                    continue;
                }
                let resource = load_adapted_resource_manifest(Some(path), resource)?;
                resources.push(ImportedManifest::Resource(resource));
            }
        }
        if !extensions_only && let Some(resource_manifests) = &manifest_list.resources {
            for res_manifest in resource_manifests {
                if !evaluate_condition(res_manifest.condition.as_deref(), lookup_cache)? {
                    debug!("{}", t!("discovery.commandDiscovery.conditionNotMet", path = path.to_string_lossy(), condition = res_manifest.condition.as_ref() : {:?}, resource = res_manifest.resource_type));
                    continue;
                }
                let resource = load_resource_manifest(Some(path), res_manifest, true)?;
                resources.push(ImportedManifest::Resource(resource));
            }
        }
        if let Some(extension_manifests) = &manifest_list.extensions {
            for ext_manifest in extension_manifests {
                if !evaluate_condition(ext_manifest.condition.as_deref(), lookup_cache)? {
                    debug!("{}", t!("discovery.commandDiscovery.conditionNotMet", path = path.to_string_lossy(), condition = ext_manifest.condition.as_ref() : {:?}, resource = ext_manifest.r#type));
                    continue;
                }
                let extension = load_extension_manifest(Some(path), ext_manifest)?;
                resources.push(ImportedManifest::Extension(extension));
            }
        }
        return Ok(resources);
    }
    Err(DscError::InvalidManifest(t!("discovery.commandDiscovery.invalidManifestFile", resource = path.to_string_lossy()).to_string()))
}

pub fn load_adapted_resource_manifest(path: Option<&Path>, manifest: &AdaptedDscResourceManifest) -> Result<DscResource, DscError> {
    import_adapted_resource_manifest(path, manifest, true)
}

fn import_adapted_resource_manifest(path: Option<&Path>, manifest: &AdaptedDscResourceManifest, verify_paths: bool) -> Result<DscResource, DscError> {
    if manifest.version.is_date_version() {
        warn!("{}", t!(
            "discovery.commandDiscovery.invalidManifestVersion",
            path = path.map(|p| p.to_string_lossy()).unwrap_or_default(),
            version = manifest.version
        ));
    }

    if AdaptedDscResourceManifest::is_deprecated_schema_uri(&manifest.schema_version) {
        warn!("{}", t!(
            "discovery.commandDiscovery.adaptedResourceDeprecatedSchemaUri",
            path = path.map(|p| p.to_string_lossy()).unwrap_or_default(),
            uri = manifest.schema_version,
            default_uri = AdaptedDscResourceManifest::default_schema_id_uri()
        ));
    }

    let mut resource = DscResource::new();
    let directory = path.and_then(|p| p.parent()).unwrap_or_else(|| Path::new("")).to_path_buf();
    match &manifest.path_or_content {
        AdaptedPathOrContent::Path(resource_path) if verify_paths => {
            let resource_path = directory.join(resource_path);
            if !resource_path.exists() {
                return Err(DscError::InvalidManifest(t!("discovery.commandDiscovery.adaptedResourcePathNotFound", path = resource_path.to_string_lossy(), resource = manifest.type_name).to_string()));
            }
            resource.path = Some(resource_path);
        },
        AdaptedPathOrContent::Content(content) => {
            resource.path = None;
            resource.adapted_content = Some(content.clone());
        },
        AdaptedPathOrContent::Path(_) => {},
    }

    resource.type_name = manifest.type_name.clone();
    resource.kind = Kind::Resource;
    resource.implemented_as = None;
    resource.deprecation_message = manifest.deprecation_message.clone();
    resource.description = manifest.description.clone();
    resource.version = manifest.version.clone();
    resource.capabilities = manifest.capabilities.clone();
    resource.require_adapter = Some(manifest.require_adapter.clone());
    resource.directory = if directory.as_os_str().is_empty() {
        None
    } else {
        Some(directory.to_path_buf())
    };
    resource.manifest = None;
    resource.adapted_manifest = Some(manifest.clone());
    resource.schema = Some(manifest.schema.clone());

    Ok(resource)
}

fn load_resource_manifest(path: Option<&Path>, manifest: &ResourceManifest, verify_executables: bool) -> Result<DscResource, DscError> {
    if manifest.kind == Some(Kind::ConfigResource) {
        return Err(DscError::InvalidManifest(t!("configResource.invalidDefinition").to_string()));
    }
    if manifest.kind == Some(Kind::Adapter) && manifest.adapter.is_none() {
        return Err(DscError::InvalidManifest(t!(
            "discovery.commandDiscovery.missingAdapterDefinition", resource = manifest.resource_type
        ).to_string()));
    }
    manifest.validate_transport()?;
    if manifest.version.is_date_version() {
        warn!("{}", t!(
            "discovery.commandDiscovery.invalidManifestVersion",
            path = path.map(|p| p.to_string_lossy()).unwrap_or_default(),
            version = manifest.version
        ));
    }

    let kind = if let Some(kind) = manifest.kind.clone() {
        kind
    } else if manifest.adapter.is_some() {
        Kind::Adapter
    } else {
        Kind::Resource
    };

    let mut capabilities: HashSet<ResourceCapability> = HashSet::new();
    let parent = path.and_then(|p| p.parent());
    let verify_command = |operation: &str, executable: &str| {
        if verify_executables {
            verify_executable(&manifest.resource_type, operation, executable, parent);
        }
    };
    if let Some(rpc) = &manifest.jsonrpc {
        verify_command("jsonrpc", &rpc.executable);
    }
    if let Some(get) = &manifest.get {
        verify_command("get", &get.executable);
        capabilities.insert(ResourceCapability::Get);
    }
    if let Some(set) = &manifest.set {
        verify_command("set", &set.executable);
        capabilities.insert(ResourceCapability::Set);
        if set.handles_exist == Some(true) {
            capabilities.insert(ResourceCapability::SetHandlesExist);
        }
        if set.supports_what_if == Some(true) || set.args.as_ref().is_some_and(|args| args_contains_what_if(args)) {
            capabilities.insert(ResourceCapability::SetWhatIf);
        }
    }
    if let Some(test) = &manifest.test {
        verify_command("test", &test.executable);
        capabilities.insert(ResourceCapability::Test);
    }
    if let Some(delete) = &manifest.delete {
        verify_command("delete", &delete.executable);
        capabilities.insert(ResourceCapability::Delete);
        if delete.supports_what_if == Some(true) || delete.args.as_ref().is_some_and(|args| args_contains_what_if(args)) {
            capabilities.insert(ResourceCapability::DeleteWhatIf);
        }
    }
    if let Some(export) = &manifest.export {
        verify_command("export", &export.executable);
        capabilities.insert(ResourceCapability::Export);
    }
    if let Some(resolve) = &manifest.resolve {
        verify_command("resolve", &resolve.executable);
        capabilities.insert(ResourceCapability::Resolve);
    }
    if let Some(SchemaKind::Command(command)) = &manifest.schema {
        verify_command("schema", &command.executable);
    }
    if let Some(what_if) = &manifest.what_if {
        verify_command("what-if", &what_if.executable);
        capabilities.insert(ResourceCapability::SetWhatIf);
    }

    let mut resource = DscResource::new();
    let mut capabilities: Vec<ResourceCapability> = capabilities.into_iter().collect();
    capabilities.sort();
    resource.type_name = manifest.resource_type.clone();
    resource.author = manifest.author.clone();
    resource.kind = kind;
    resource.implemented_as = Some(ImplementedAs::Command);
    resource.deprecation_message = manifest.deprecation_message.clone();
    resource.description = manifest.description.clone();
    resource.version = manifest.version.clone();
    resource.capabilities = capabilities;
    resource.path = path.map(|p| p.to_path_buf());
    resource.directory = path.and_then(|p| p.parent()).map(|p| p.to_path_buf());
    resource.manifest = Some(manifest.clone());

    Ok(resource)
}

fn args_contains_what_if(args: &[SetDeleteArgKind]) -> bool {
    args.iter().any(|arg| matches!(arg, SetDeleteArgKind::WhatIf{ what_if_arg: _ }))
}

fn load_extension_manifest(path: Option<&Path>, manifest: &ExtensionManifest) -> Result<DscExtension, DscError> {
    let mut capabilities: Vec<dscextension::Capability> = vec![];
    let parent = path.and_then(|p| p.parent());
    if let Some(discover) = &manifest.discover {
        let executable = match &discover.method {
            crate::extensions::jsonrpc::ExtensionMethod::Command(command) => &command.executable,
            crate::extensions::jsonrpc::ExtensionMethod::JsonRpc { jsonrpc } => &jsonrpc.executable,
        };
        verify_executable(&manifest.r#type, "discover", executable, parent);
        capabilities.push(dscextension::Capability::Discover);
    }
    if let Some(secret) = &manifest.secret {
        let executable = match secret {
            crate::extensions::jsonrpc::ExtensionMethod::Command(command) => &command.executable,
            crate::extensions::jsonrpc::ExtensionMethod::JsonRpc { jsonrpc } => &jsonrpc.executable,
        };
        verify_executable(&manifest.r#type, "secret", executable, parent);
        capabilities.push(dscextension::Capability::Secret);
    }
    if let Some(install) = &manifest.install {
        let executable = match install {
            crate::extensions::jsonrpc::ExtensionMethod::Command(command) => {
                command.validate()?;
                &command.executable
            },
            crate::extensions::jsonrpc::ExtensionMethod::JsonRpc { jsonrpc } => &jsonrpc.executable,
        };
        verify_executable(&manifest.r#type, "install", executable, parent);
        capabilities.push(dscextension::Capability::Install);
    }
    let import = if let Some(import) = &manifest.import {
        verify_executable(&manifest.r#type, "import", &import.executable, parent);
        capabilities.push(dscextension::Capability::Import);
        if import.file_extensions.is_empty() {
            warn!("{}", t!("discovery.commandDiscovery.importExtensionsEmpty", extension = manifest.r#type));
            None
        } else {
            Some(import.clone())
        }
    } else {
        None
    };

    let extension = DscExtension {
        type_name: manifest.r#type.clone(),
        deprecation_message: manifest.deprecation_message.clone(),
        description: manifest.description.clone(),
        version: manifest.version.clone(),
        capabilities,
        import,
        path: path.map(|p| p.to_path_buf()),
        directory: path.and_then(|p| p.parent()).map(|p| p.to_path_buf()).unwrap_or_default(),
        manifest: serde_json::to_value(manifest)?,
        ..Default::default()
    };

    Ok(extension)
}

pub fn verify_executable(resource: &str, operation: &str, executable: &str, directory: Option<&Path>) {
    if executable.is_empty() { return; }
    if canonicalize_which(executable, directory).is_err() {
        info!("{}", t!("discovery.commandDiscovery.executableNotFound", resource = resource, operation = operation, executable = executable));
    }
}

fn add_resources_to_lookup_table(adapted_resources: &DiscoveryCache)
{
    let mut lookup_table = load_adapted_resources_lookup_table();

    let mut lookup_table_changed = false;
    for (resource_name, res_vec) in adapted_resources {
        if let Some(resource) = &res_vec[0].as_dsc_resource() && let Some(adapter_name) = &resource.require_adapter {
            let new_value = adapter_name.to_string();
            let oldvalue = lookup_table.insert(resource_name.to_string().to_lowercase(), new_value.clone());
            if !lookup_table_changed && (oldvalue.is_none() || oldvalue.is_some_and(|val| val != new_value)) {
                lookup_table_changed = true;
            }
        } else {
            debug!("{}", t!("discovery.commandDiscovery.resourceMissingRequireAdapter", resource = resource_name));
        }
    }
    if lookup_table_changed {
        save_adapted_resources_lookup_table(&lookup_table);
    }
}

fn save_adapted_resources_lookup_table(lookup_table: &HashMap<String, String>)
{
    if let Ok(lookup_table_json) = serde_json::to_string(&lookup_table) {
        let file_path = get_lookup_table_file_path();
        debug!("{}", t!("discovery.commandDiscovery.savingLookupTable", count = lookup_table.len(), path = file_path : {:?}));

        let path = std::path::Path::new(&file_path);
        if let Some(prefix) = path.parent() {
            if create_dir_all(prefix).is_ok()  {
                if write(file_path.clone(), lookup_table_json).is_err() {
                    info!("{}", t!("discovery.commandDiscovery.failedWriteLookupTable", path = file_path : {:?}));
                }
            } else {
                info!("{}", t!("discovery.commandDiscovery.failedCreateLookupTableDirectory", path = file_path : {:?}));
            }
        } else {
            info!("{}", t!("discovery.commandDiscovery.failedGetLookupTableDirectory", path = file_path : {:?}));
        }
    } else {
        info!("{}", t!("discovery.commandDiscovery.failedSerializeLookupTable"));
    }
}

fn load_adapted_resources_lookup_table() -> HashMap<String, String>
{
    let file_path = get_lookup_table_file_path();

    let lookup_table: HashMap<String, String> = match read(file_path.clone()){
        Ok(data) => { serde_json::from_slice(&data).unwrap_or_default() },
        Err(_) => { HashMap::new() }
    };

    debug!("{}", t!("discovery.commandDiscovery.readLookupTable", count = lookup_table.len(), path = file_path : {:?}));
    lookup_table
}

#[cfg(target_os = "windows")]
fn get_lookup_table_file_path() -> String
{
    // $env:LocalAppData+"dsc\AdaptedResourcesLookupTable.json"
    let Ok(local_app_data_path) = std::env::var("LocalAppData") else { return String::new(); };

    Path::new(&local_app_data_path).join("dsc").join("AdaptedResourcesLookupTable.json").display().to_string()
}

#[cfg(not(target_os = "windows"))]
fn get_lookup_table_file_path() -> String
{
    // $env:HOME+".dsc/AdaptedResourcesLookupTable.json"
    let Ok(home_path) = std::env::var("HOME") else { return String::new(); };
    Path::new(&home_path).join(".dsc").join("AdaptedResourcesLookupTable.json").display().to_string()
}
