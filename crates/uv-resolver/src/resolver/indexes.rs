use std::collections::BTreeSet;

use crate::resolver::ForkMap;
use crate::{DependencyMode, Manifest, PythonRequirement, ResolverEnvironment};
use uv_distribution_types::{IndexMetadata, RequirementSource, ResolutionRecorder};
use uv_normalize::PackageName;
use uv_pep508::MarkerTree;
use uv_preview::PreviewFeature;

/// A map of package names to their explicit index.
///
/// For example, given:
/// ```toml
/// [[tool.uv.index]]
/// name = "pytorch"
/// url = "https://download.pytorch.org/whl/cu130"
///
/// [tool.uv.sources]
/// torch = { index = "pytorch" }
/// ```
///
/// [`Indexes`] would contain a single entry mapping `torch` to `https://download.pytorch.org/whl/cu130`.
#[derive(Debug, Default, Clone)]
pub(crate) struct Indexes {
    pins: ForkMap<IndexMetadata>,
    recorder: Option<ResolutionRecorder>,
    pub(super) fork_markers: BTreeSet<MarkerTree>,
}

impl Indexes {
    /// Determine the set of explicit, pinned indexes in the [`Manifest`].
    pub(crate) fn from_manifest(
        manifest: &Manifest,
        env: &ResolverEnvironment,
        dependencies: DependencyMode,
        python_requirement: &PythonRequirement,
    ) -> Self {
        let mut pins = ForkMap::default();

        for requirement in manifest.requirements(env, dependencies) {
            let RequirementSource::Registry {
                index: Some(index), ..
            } = &requirement.source
            else {
                continue;
            };
            if env.marker_environment().is_none()
                && requirement
                    .marker
                    .is_disjoint(python_requirement.to_marker_tree())
            {
                continue;
            }
            pins.add(requirement.as_ref(), index.clone());
        }

        // Restrict index forks to workspace locks. Pip and tool resolutions have no
        // workspace members, and pip compile can emit only one set of hashes for a
        // package version even if different forks select different registries.
        let mut fork_markers = BTreeSet::new();
        if env.marker_environment().is_none()
            && !manifest.workspace_members.is_empty()
            && uv_preview::is_enabled(PreviewFeature::LockWithoutMetadata)
            // Lock markers must cover the entire range between the Python bounds.
            // Splitting around an excluded release could query an index solely for
            // that release, so only introduce forks for contiguous Python ranges.
            && python_requirement.contiguous_workspace_python
        {
            // Split only when an unpinned requirement needs the package both inside and
            // outside the pin's marker. A constraint alone doesn't request the package.
            for requirement in manifest.user_requirements(env, dependencies) {
                let RequirementSource::Registry { index: None, .. } = &requirement.source else {
                    continue;
                };
                for marker in pins.matching_markers(&requirement.name, env) {
                    let requested = requirement
                        .marker
                        .without_extras()
                        .and(python_requirement.to_marker_tree());
                    if !requested.is_disjoint(marker) && !requested.is_disjoint(marker.negate()) {
                        fork_markers.insert(marker);
                    }
                }
            }
        }

        Self {
            pins,
            fork_markers,
            recorder: manifest.recorder.clone(),
        }
    }

    /// Returns `true` if the map contains any indexes for a package.
    pub(crate) fn contains_key(&self, name: &PackageName) -> bool {
        if let Some(recorder) = &self.recorder {
            recorder.source_policy(name);
        }
        self.pins.contains_key(name)
    }

    /// Return the explicit index used for a package in the given fork.
    pub(crate) fn get(&self, name: &PackageName, env: &ResolverEnvironment) -> Vec<&IndexMetadata> {
        if let Some(recorder) = &self.recorder {
            recorder.source_policy(name);
        }
        self.pins.get(name, env)
    }
}
