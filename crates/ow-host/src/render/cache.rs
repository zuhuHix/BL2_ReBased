use super::*;

/// Source file identity `(path, len, mtime)` recorded in a [`GpuTextureDiskCache`] manifest so any
/// modified, resized, or missing `.tfc`/package file invalidates cached packs immediately.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceFileStamp {
    pub path: String,
    pub len: u64,
    pub mtime_secs: u64,
    pub mtime_nanos: u32,
}

impl SourceFileStamp {
    /// Captures `(path, len, mtime)` from filesystem metadata.
    pub fn from_path(path: &Path) -> Result<Self, String> {
        let meta = std::fs::metadata(path)
            .map_err(|e| format!("stat {}: {e}", path.display()))?;
        let modified = meta
            .modified()
            .map_err(|e| format!("mtime {}: {e}", path.display()))?;
        let since_epoch = modified
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO);
        Ok(Self {
            path: path.to_string_lossy().into_owned(),
            len: meta.len(),
            mtime_secs: since_epoch.as_secs(),
            mtime_nanos: since_epoch.subsec_nanos(),
        })
    }

    /// Returns `true` iff the file still exists on disk with identical byte length and mtime.
    pub fn matches_disk(&self) -> bool {
        let Ok(current) = Self::from_path(Path::new(&self.path)) else {
            return false;
        };
        current.len == self.len
            && current.mtime_secs == self.mtime_secs
            && current.mtime_nanos == self.mtime_nanos
    }
}

/// Pixel format stored inside a [`CachedGpuTexture`] entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CachedTextureFormat {
    Rgba8,
    Bc1,
    Bc3,
}

impl CachedTextureFormat {
    fn tag(self) -> u8 {
        match self {
            Self::Rgba8 => 0,
            Self::Bc1 => 1,
            Self::Bc3 => 2,
        }
    }

    fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Rgba8),
            1 => Some(Self::Bc1),
            2 => Some(Self::Bc3),
            _ => None,
        }
    }

    fn expected_mip_bytes(self, width: u32, height: u32) -> Option<usize> {
        if width == 0 || height == 0 {
            return None;
        }
        match self {
            Self::Rgba8 => (width as usize).checked_mul(height as usize)?.checked_mul(4),
            Self::Bc1 => CompressedFormat::Bc1.expected_bytes(width, height).ok(),
            Self::Bc3 => CompressedFormat::Bc3.expected_bytes(width, height).ok(),
        }
    }
}

/// One mip level inside a [`CachedGpuTexture`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedTextureMip {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Pure-Rust GPU-ready pre-decoded texture/lightmap payload persisted by [`GpuTextureDiskCache`]
/// (**UNVERIFIED** host cache representation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedGpuTexture {
    pub format: CachedTextureFormat,
    pub mips: Vec<CachedTextureMip>,
    /// Optional precomputed mip-0 opacity (`Some(true)` means every pixel has alpha 255).
    pub opaque: Option<bool>,
}

impl CachedGpuTexture {
    /// Extracts the uploadable mip chain from `gpu_tex` (respecting `max_dimension` and `prefer_bc`).
    /// Returns `Some((cached, from_tfc))` when at least one valid mip fits `max_dimension`.
    pub fn from_gpu_texture(
        gpu_tex: GpuTexture,
        max_dimension: u32,
        prefer_bc: bool,
    ) -> Option<(Self, bool)> {
        if max_dimension == 0 {
            return None;
        }
        match gpu_tex {
            GpuTexture::Compressed(compressed) => {
                let from_tfc = !compressed.cache_name.is_empty();
                let chain = bc_mip_chain(&compressed, max_dimension);
                if prefer_bc && !chain.is_empty() {
                    let format = match compressed.format {
                        CompressedFormat::Bc1 => CachedTextureFormat::Bc1,
                        CompressedFormat::Bc3 => CachedTextureFormat::Bc3,
                        _ => return None,
                    };
                    let mut mips = Vec::with_capacity(chain.len());
                    for idx in chain {
                        let m = compressed.mips.get(idx)?;
                        mips.push(CachedTextureMip {
                            width: m.width,
                            height: m.height,
                            data: m.data.clone(),
                        });
                    }
                    return Some((
                        Self {
                            format,
                            mips,
                            opaque: None,
                        },
                        from_tfc,
                    ));
                }
                let rgba_asset = compressed.to_rgba().ok()?;
                Self::from_rgba_asset(rgba_asset, max_dimension).map(|c| (c, from_tfc))
            }
            GpuTexture::Rgba(asset) => {
                let from_tfc = !asset.cache_name.is_empty();
                Self::from_rgba_asset(asset, max_dimension).map(|c| (c, from_tfc))
            }
            other => {
                let rgba_asset = other.to_rgba().ok()?;
                let from_tfc = !rgba_asset.cache_name.is_empty();
                Self::from_rgba_asset(rgba_asset, max_dimension).map(|c| (c, from_tfc))
            }
        }
    }

    fn from_rgba_asset(asset: TextureAsset, max_dimension: u32) -> Option<Self> {
        if max_dimension == 0 {
            return None;
        }
        let chain = mip_chain(&asset, max_dimension);
        if chain.is_empty() {
            return None;
        }
        let mut mips = Vec::with_capacity(chain.len());
        for idx in chain {
            let m = asset.mips.get(idx)?;
            if Self::validate_rgba_len(m.width, m.height, m.rgba.len()).is_none() {
                return None;
            }
            mips.push(CachedTextureMip {
                width: m.width,
                height: m.height,
                data: m.rgba.clone(),
            });
        }
        Some(Self {
            format: CachedTextureFormat::Rgba8,
            mips,
            opaque: None,
        })
    }

    fn validate_rgba_len(width: u32, height: u32, len: usize) -> Option<()> {
        let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
        (expected == len && width > 0 && height > 0).then_some(())
    }

    pub(super) fn total_payload_bytes(&self) -> usize {
        self.mips.iter().map(|m| m.data.len()).sum()
    }
}

/// Pure-Rust versioned on-disk cache for pre-decoded map texture/lightmap packs (`OWTX` v1, stored
/// under `OPENWILLOW_CACHE_DIR/tex_v1` or `<repo_root>/local/cache/tex_v1/`).
///
/// Disabled by default under `#[cfg(test)]` unless an explicit directory is passed via
/// [`GpuTextureDiskCache::at_dir`]; validates exact `(path, len, mtime)` source manifests and an
/// FNV-1a-64 integrity checksum on every load (**UNVERIFIED** host cache format).
#[derive(Debug, Clone)]
pub struct GpuTextureDiskCache {
    pub(super) dir: PathBuf,
}

impl GpuTextureDiskCache {
    /// Returns the default on-disk cache directory, or `None` in `#[cfg(test)]` or when
    /// `OPENWILLOW_CACHE_DIR` is explicitly disabled (`"0"`, `"off"`, `"disable"`).
    pub fn default_dir() -> Option<PathBuf> {
        #[cfg(test)]
        {
            None
        }
        #[cfg(not(test))]
        {
            let env_override = std::env::var_os(crate::gpu::CACHE_DIR_ENV);
            if let Some(raw) = env_override.as_deref()
                && let Some(text) = raw.to_str()
            {
                let trimmed = text.trim();
                if trimmed.eq_ignore_ascii_case("0")
                    || trimmed.eq_ignore_ascii_case("off")
                    || trimmed.eq_ignore_ascii_case("disable")
                {
                    return None;
                }
            }
            let exe = std::env::current_exe().ok();
            Some(
                crate::gpu::resolve_cache_root(env_override.as_deref(), exe.as_deref())
                    .join(TEXTURE_CACHE_SUBDIR),
            )
        }
    }

    /// Creates a cache rooted at an explicit directory (used in tests and custom callers).
    pub fn at_dir(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Computes a deterministic 64-bit hex cache key for all texture/lightmap/shadowmap candidate
    /// paths referenced by `plan`.
    pub fn plan_pack_key(plan: &DrawPlan) -> String {
        let mut paths: BTreeSet<&str> = BTreeSet::new();
        for slot in &plan.slots {
            for c in &slot.diffuse {
                paths.insert(c.path.as_str());
            }
            for c in &slot.normal_candidates {
                paths.insert(c.path.as_str());
            }
            for c in &slot.emissive_candidates {
                paths.insert(c.path.as_str());
            }
            for c in &slot.specular_candidates {
                paths.insert(c.path.as_str());
            }
            if let Some(sky) = &slot.sky {
                paths.insert(sky.strip.as_str());
                paths.insert(sky.clouds.as_str());
            }
        }
        for l in &plan.lightings {
            for tex in &l.textures {
                if let Some(p) = tex.as_deref() {
                    paths.insert(p);
                }
            }
            if let Some(p) = l.shadow.as_deref() {
                paths.insert(p);
            }
        }
        let mut h = FNV1A_OFFSET_BASIS;
        h = fnv1a_64_update(h, &(plan.slots.len() as u64).to_le_bytes());
        h = fnv1a_64_update(h, &(plan.lightings.len() as u64).to_le_bytes());
        for p in paths {
            h = fnv1a_64_update(h, p.as_bytes());
            h = fnv1a_64_update(h, &[0]);
        }
        format!("texpack_{h:016x}")
    }

    /// Discovers deterministic `(path, len, mtime)` stamps for the installed game's `.tfc` and
    /// `.upk` files when `OPENWILLOW_BL2` / `OW_BL2_ROOT` / `OW_GAME_DIR` / `BL2_GAME_DIR` points
    /// to a valid install directory so patching either a `.tfc` stream or an inline `.upk`
    /// texture/lightmap/shadowmap invalidates cached `.owtx` packs immediately.
    pub fn discover_install_source_stamps() -> Vec<SourceFileStamp> {
        let root = ["OPENWILLOW_BL2", "OW_BL2_ROOT", "OW_GAME_DIR", "BL2_GAME_DIR"]
            .into_iter()
            .find_map(|k| std::env::var_os(k).filter(|v| !v.is_empty()))
            .map(PathBuf::from);
        let Some(root) = root else {
            return Vec::new();
        };
        let cooked = if root.join("WillowGame").join("CookedPCConsole").is_dir() {
            root.join("WillowGame").join("CookedPCConsole")
        } else if root.join("CookedPCConsole").is_dir() {
            root.join("CookedPCConsole")
        } else if root.is_dir() {
            root
        } else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(&cooked) else {
            return Vec::new();
        };
        let mut paths = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let is_source = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("tfc") || e.eq_ignore_ascii_case("upk"));
            if is_source && path.is_file() {
                paths.push(path);
            }
        }
        paths.sort();
        let mut stamps = Vec::with_capacity(paths.len());
        for path in paths {
            if let Ok(stamp) = SourceFileStamp::from_path(&path) {
                stamps.push(stamp);
            }
        }
        stamps
    }

    fn is_valid_pack_key(pack_key: &str) -> bool {
        !pack_key.is_empty()
            && pack_key.len() <= 128
            && pack_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    }

    fn pack_path(&self, pack_key: &str) -> Option<PathBuf> {
        Self::is_valid_pack_key(pack_key)
            .then(|| self.dir.join(format!("{pack_key}.owtx")))
    }

    /// Loads a validated texture/lightmap pack from disk. Returns `None` on missing file, corrupt
    /// header/body, version mismatch, checksum failure, or any stale `(path, len, mtime)` manifest
    /// entry.
    pub fn load_pack(
        &self,
        pack_key: &str,
        expected_stamps: &[SourceFileStamp],
    ) -> Option<DetMap<String, CachedGpuTexture>> {
        let path = self.pack_path(pack_key)?;
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() < 16 || meta.len() > MAX_TEXTURE_CACHE_FILE_BYTES as u64 {
            return None;
        }
        let raw = std::fs::read(&path).ok()?;
        if raw.len() < 16 || raw.len() > MAX_TEXTURE_CACHE_FILE_BYTES {
            return None;
        }
        if &raw[0..4] != TEXTURE_CACHE_MAGIC {
            return None;
        }
        let version = u32::from_le_bytes(raw[4..8].try_into().ok()?);
        if version != TEXTURE_CACHE_VERSION {
            return None;
        }
        let stored_checksum = u64::from_le_bytes(raw[8..16].try_into().ok()?);
        let body = &raw[16..];
        let mut calc = fnv1a_64_update(FNV1A_OFFSET_BASIS, &raw[4..8]);
        calc = fnv1a_64_update(calc, body);
        if calc != stored_checksum {
            return None;
        }

        let mut pos = 0usize;
        let read_u8 = |pos: &mut usize| -> Option<u8> {
            let b = *body.get(*pos)?;
            *pos = pos.checked_add(1)?;
            Some(b)
        };
        let read_u32 = |pos: &mut usize| -> Option<u32> {
            let end = pos.checked_add(4)?;
            let slice = body.get(*pos..end)?;
            *pos = end;
            Some(u32::from_le_bytes(slice.try_into().ok()?))
        };
        let read_u64 = |pos: &mut usize| -> Option<u64> {
            let end = pos.checked_add(8)?;
            let slice = body.get(*pos..end)?;
            *pos = end;
            Some(u64::from_le_bytes(slice.try_into().ok()?))
        };
        let read_str = |pos: &mut usize, max_len: usize| -> Option<String> {
            let len = read_u32(pos)? as usize;
            if len > max_len {
                return None;
            }
            let end = pos.checked_add(len)?;
            let bytes = body.get(*pos..end)?;
            *pos = end;
            std::str::from_utf8(bytes).ok().map(ToOwned::to_owned)
        };

        let manifest_count = read_u32(&mut pos)? as usize;
        if manifest_count == 0 || manifest_count > MAX_TEXTURE_CACHE_MANIFEST {
            return None;
        }
        let mut stored_stamps =
            Vec::with_capacity(manifest_count.min(body.len().saturating_sub(pos) / 24));
        for _ in 0..manifest_count {
            let stamp_path = read_str(&mut pos, 4096)?;
            let len = read_u64(&mut pos)?;
            let mtime_secs = read_u64(&mut pos)?;
            let mtime_nanos = read_u32(&mut pos)?;
            if mtime_nanos >= 1_000_000_000 {
                return None;
            }
            stored_stamps.push(SourceFileStamp {
                path: stamp_path,
                len,
                mtime_secs,
                mtime_nanos,
            });
        }
        if !expected_stamps.is_empty() {
            let mut sorted_expected = expected_stamps.to_vec();
            sorted_expected.sort();
            let mut sorted_stored = stored_stamps.clone();
            sorted_stored.sort();
            if sorted_expected != sorted_stored {
                return None;
            }
        }
        if !stored_stamps.iter().all(SourceFileStamp::matches_disk) {
            return None;
        }

        let entry_count = read_u32(&mut pos)? as usize;
        if entry_count > MAX_TEXTURE_CACHE_ENTRIES {
            return None;
        }
        let mut map = DetMap::new();
        for _ in 0..entry_count {
            let key = read_str(&mut pos, 2048)?;
            let fmt_tag = read_u8(&mut pos)?;
            let format = CachedTextureFormat::from_tag(fmt_tag)?;
            let opaque_tag = read_u8(&mut pos)?;
            let opaque = match opaque_tag {
                0 => None,
                1 => Some(false),
                2 => Some(true),
                _ => return None,
            };
            let mip_count = read_u32(&mut pos)? as usize;
            if mip_count == 0 || mip_count > MAX_TEXTURE_CACHE_MIPS {
                return None;
            }
            let mut mips = Vec::with_capacity(mip_count.min(body.len().saturating_sub(pos) / 12));
            for _ in 0..mip_count {
                let width = read_u32(&mut pos)?;
                let height = read_u32(&mut pos)?;
                let data_len = read_u32(&mut pos)? as usize;
                let expected_len = format.expected_mip_bytes(width, height)?;
                if data_len != expected_len {
                    return None;
                }
                let end = pos.checked_add(data_len)?;
                let data = body.get(pos..end)?.to_vec();
                pos = end;
                mips.push(CachedTextureMip {
                    width,
                    height,
                    data,
                });
            }
            map.insert(
                key,
                CachedGpuTexture {
                    format,
                    mips,
                    opaque,
                },
            );
        }
        if pos != body.len() {
            return None;
        }
        Some(map)
    }

    /// Persists `entries` alongside `stamps` atomically (temp file + rename) under `pack_key`.
    pub fn save_pack(
        &self,
        pack_key: &str,
        stamps: &[SourceFileStamp],
        entries: &DetMap<String, CachedGpuTexture>,
    ) -> Result<PathBuf, String> {
        let Some(target) = self.pack_path(pack_key) else {
            return Err("invalid texture pack cache key".into());
        };
        if stamps.is_empty() {
            return Err("cannot save texture pack with empty source manifest".into());
        }
        if stamps.len() > MAX_TEXTURE_CACHE_MANIFEST {
            return Err("texture pack source manifest exceeds limit".into());
        }
        if entries.is_empty() {
            return Err("cannot save empty texture pack".into());
        }
        if entries.len() > MAX_TEXTURE_CACHE_ENTRIES {
            return Err("texture pack entry count exceeds limit".into());
        }
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("create texture cache dir {}: {e}", self.dir.display()))?;

        let mut sorted_stamps = stamps.to_vec();
        sorted_stamps.sort();
        let mut sorted_entries: Vec<(&String, &CachedGpuTexture)> = entries.iter().collect();
        sorted_entries.sort_by(|a, b| a.0.cmp(b.0));

        let payload_est: usize = sorted_entries
            .iter()
            .fold(0usize, |acc, (k, v)| {
                acc.saturating_add(k.len())
                    .saturating_add(32)
                    .saturating_add(v.total_payload_bytes())
            });
        let cap_est = 64usize
            .saturating_add(sorted_stamps.len().saturating_mul(64))
            .saturating_add(payload_est)
            .min(MAX_TEXTURE_CACHE_FILE_BYTES);
        let mut out = Vec::with_capacity(cap_est);
        out.extend_from_slice(TEXTURE_CACHE_MAGIC);
        out.extend_from_slice(&TEXTURE_CACHE_VERSION.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes()); // checksum placeholder

        let manifest_len =
            u32::try_from(sorted_stamps.len()).map_err(|_| "manifest length overflow")?;
        out.extend_from_slice(&manifest_len.to_le_bytes());
        for s in &sorted_stamps {
            let p_bytes = s.path.as_bytes();
            let p_len = u32::try_from(p_bytes.len()).map_err(|_| "stamp path overflow")?;
            out.extend_from_slice(&p_len.to_le_bytes());
            out.extend_from_slice(p_bytes);
            out.extend_from_slice(&s.len.to_le_bytes());
            out.extend_from_slice(&s.mtime_secs.to_le_bytes());
            out.extend_from_slice(&s.mtime_nanos.to_le_bytes());
        }

        let entry_len =
            u32::try_from(sorted_entries.len()).map_err(|_| "entry count overflow")?;
        out.extend_from_slice(&entry_len.to_le_bytes());
        for (key, tex) in &sorted_entries {
            if tex.mips.is_empty() || tex.mips.len() > MAX_TEXTURE_CACHE_MIPS {
                return Err(format!("invalid mip count for cached texture {key}"));
            }
            let k_bytes = key.as_bytes();
            let k_len = u32::try_from(k_bytes.len()).map_err(|_| "texture key overflow")?;
            out.extend_from_slice(&k_len.to_le_bytes());
            out.extend_from_slice(k_bytes);
            out.push(tex.format.tag());
            out.push(match tex.opaque {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            });
            let mip_len = u32::try_from(tex.mips.len()).map_err(|_| "mip count overflow")?;
            out.extend_from_slice(&mip_len.to_le_bytes());
            for mip in &tex.mips {
                let expected = tex
                    .format
                    .expected_mip_bytes(mip.width, mip.height)
                    .ok_or_else(|| format!("invalid mip dimensions for {key}"))?;
                if mip.data.len() != expected {
                    return Err(format!("mip byte size mismatch for {key}"));
                }
                let d_len = u32::try_from(mip.data.len()).map_err(|_| "mip bytes overflow")?;
                out.extend_from_slice(&mip.width.to_le_bytes());
                out.extend_from_slice(&mip.height.to_le_bytes());
                out.extend_from_slice(&d_len.to_le_bytes());
                out.extend_from_slice(&mip.data);
            }
        }
        if out.len() > MAX_TEXTURE_CACHE_FILE_BYTES {
            return Err(format!(
                "texture pack of {} bytes exceeds {MAX_TEXTURE_CACHE_FILE_BYTES}-byte limit",
                out.len()
            ));
        }

        let mut calc = fnv1a_64_update(FNV1A_OFFSET_BASIS, &out[4..8]);
        calc = fnv1a_64_update(calc, &out[16..]);
        out[8..16].copy_from_slice(&calc.to_le_bytes());

        let seq = TEX_CACHE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let tmp = self.dir.join(format!("{pack_key}.owtx.tmp.{pid}.{seq}"));
        std::fs::write(&tmp, &out).map_err(|e| format!("write texture cache temp: {e}"))?;
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("commit texture cache pack: {e}"));
        }
        Ok(target)
    }
}

/// Shared per-device GPU shader module, bind group layouts, pipeline layouts, samplers, 1x1
/// fallback textures, and compiled render pipelines so multiple `SceneRenderer` instances on the
/// same `wgpu::Device` (e.g. map transitions in persistent-window mode) compile WGSL and pipelines
/// only ONCE (**UNVERIFIED** host caching optimization).
///
/// Keyed by [`crate::gpu::Gpu::device_session_id`] (never raw `wgpu::Device::eq`, which compares
/// only `DeviceId` and can collide across separate `wgpu::Instance` hubs) and evicted automatically
/// when `Gpu` drops.
pub(super) struct SharedDeviceResources {
    pub(super) device: wgpu::Device,
    pub(super) shader: wgpu::ShaderModule,
    pub(super) globals_layout: wgpu::BindGroupLayout,
    pub(super) material_layout: wgpu::BindGroupLayout,
    pub(super) lighting_layout: wgpu::BindGroupLayout,
    pub(super) layout: wgpu::PipelineLayout,
    pub(super) depth_prepass_layout: wgpu::PipelineLayout,
    pub(super) shadow_globals_layout: wgpu::BindGroupLayout,
    pub(super) shadow_opaque_pipeline: wgpu::RenderPipeline,
    pub(super) shadow_masked_pipeline: wgpu::RenderPipeline,
    pub(super) edge_apply_layout: wgpu::BindGroupLayout,
    pub(super) edge_apply_pipeline: wgpu::RenderPipeline,
    pub(super) height_fog_layout: wgpu::BindGroupLayout,
    pub(super) height_fog_pipeline: wgpu::RenderPipeline,
    pub(super) light_attenuation_layout: wgpu::BindGroupLayout,
    pub(super) light_attenuation_pipeline: wgpu::RenderPipeline,
    pub(super) scene_copy_layout: wgpu::BindGroupLayout,
    pub(super) scene_copy_pipeline: wgpu::RenderPipeline,
    pub(super) shadow_sampler: wgpu::Sampler,
    pub(super) sampler: wgpu::Sampler,
    /// Shared clamp-to-edge linear sampler used by both sky strips and baked lightmap/shadow atlases.
    pub(super) clamp_sampler: wgpu::Sampler,
    /// Full 3×3 `(AddressX, AddressY)` linear sampler table (`[Wrap, Clamp, Mirror] × [Wrap, Clamp, Mirror]`)
    /// so cooked `Texture2D.{AddressX, AddressY}` flags bind exact U/V addressing without heuristics.
    pub(super) samplers_uv: [wgpu::Sampler; 9],
    pub(super) grey: wgpu::TextureView,
    pub(super) white: wgpu::TextureView,
    pub(super) white_linear: wgpu::TextureView,
    pub(super) black_srgb: wgpu::TextureView,
    pub(super) flat_normal: wgpu::TextureView,
    pub(super) default_lighting: wgpu::BindGroup,
    pub(super) pipelines: Mutex<DetMap<(Pass, bool, bool), wgpu::RenderPipeline>>,
    pub(super) depth_prepass_pipelines: Mutex<DetMap<(bool, bool), wgpu::RenderPipeline>>,
    pub(super) sm3_dynamic_lights_pipelines: Mutex<DetMap<(bool, bool), wgpu::RenderPipeline>>,
    #[cfg(test)]
    pub(super) shader_module_compiles: AtomicUsize,
    #[cfg(test)]
    pub(super) render_pipeline_compiles: AtomicUsize,
}

/// Explicit RAII handle to compiled scene shaders, layouts, samplers, fallback textures, and
/// render pipelines bound to one `wgpu::Device` (for headless multi-scene callers and tests).
#[derive(Clone)]
pub struct DeviceRenderCache(pub(super) Arc<SharedDeviceResources>);

impl DeviceRenderCache {
    /// Compiles the scene WGSL shader module and allocates shared layouts/samplers/fallbacks ONCE
    /// for `(device, queue)`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self(Arc::new(SharedDeviceResources::create(device, queue)))
    }

    #[cfg(test)]
    pub(super) fn shader_module_compiles(&self) -> usize {
        self.0.shader_module_compiles.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(super) fn render_pipeline_compiles(&self) -> usize {
        self.0.render_pipeline_compiles.load(Ordering::Relaxed)
    }
}

pub(super) static DEVICE_RESOURCE_CACHE: OnceLock<Mutex<Vec<(u64, Arc<SharedDeviceResources>)>>> =
    OnceLock::new();

/// Evicts the cached shared shader/pipeline resources for `session_id` (called by `Drop for Gpu`).
pub(crate) fn evict_device_resource_cache(session_id: u64) {
    if let Some(cache) = DEVICE_RESOURCE_CACHE.get() {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|(id, _)| *id != session_id);
    }
}

/// Clears the process-wide shared per-device shader/pipeline resource cache.
pub fn clear_device_resource_cache() {
    if let Some(cache) = DEVICE_RESOURCE_CACHE.get() {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.clear();
    }
}

/// Number of device sessions currently retained in the process-wide shader/pipeline cache
/// (`<= DEVICE_RESOURCE_CACHE_CAPACITY`; **UNVERIFIED** host diagnostic).
pub fn device_resource_cache_len() -> usize {
    DEVICE_RESOURCE_CACHE.get().map_or(0, |cache| {
        cache.lock().unwrap_or_else(|e| e.into_inner()).len()
    })
}

/// Total number of scene WGSL `ShaderModule` compilations performed in this process.
pub fn shader_module_compile_count() -> usize {
    SHADER_MODULE_COMPILES.load(Ordering::Relaxed)
}

/// Total number of scene `RenderPipeline` compilations performed in this process.
pub fn render_pipeline_compile_count() -> usize {
    RENDER_PIPELINE_COMPILES.load(Ordering::Relaxed)
}

impl SharedDeviceResources {
    pub(super) fn get_or_create_for_session(
        session_id: u64,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Arc<Self> {
        let cache = DEVICE_RESOURCE_CACHE.get_or_init(|| Mutex::new(Vec::new()));
        {
            let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pos) = guard
                .iter()
                .position(|(id, entry)| *id == session_id && entry.device == *device)
            {
                let (id, entry) = guard.remove(pos);
                let out = Arc::clone(&entry);
                guard.push((id, entry));
                return out;
            }
        }
        let created = Arc::new(Self::create(device, queue));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = guard
            .iter()
            .position(|(id, entry)| *id == session_id && entry.device == *device)
        {
            let (id, entry) = guard.remove(pos);
            let out = Arc::clone(&entry);
            guard.push((id, entry));
            return out;
        }
        guard.push((session_id, Arc::clone(&created)));
        while guard.len() > DEVICE_RESOURCE_CACHE_CAPACITY {
            guard.remove(0);
        }
        created
    }

    pub(super) fn create(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        #[cfg(test)]
        let mut shader_compiles = 0usize;
        SHADER_MODULE_COMPILES.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        {
            shader_compiles += 1;
        }
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniform = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[
                uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                uniform(1, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let shadow_globals_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("directional shadow globals"),
                entries: &[uniform(0, wgpu::ShaderStages::VERTEX)],
            });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material"),
            entries: &[
                texture_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(2),
                uniform(3, wgpu::ShaderStages::VERTEX_FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(5),
                texture_entry(6),
                texture_entry(7),
            ],
        });
        let lighting_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lighting"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[
                Some(&globals_layout),
                Some(&material_layout),
                Some(&lighting_layout),
            ],
            immediate_size: 0,
        });
        let depth_prepass_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("scene depth prepass"),
                bind_group_layouts: &[Some(&globals_layout)],
                immediate_size: 0,
            });
        let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("directional shadow shader"),
            source: wgpu::ShaderSource::Wgsl(SHADOW_SHADER.into()),
        });
        let shadow_opaque_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("directional shadow opaque"),
                bind_group_layouts: &[Some(&shadow_globals_layout)],
                immediate_size: 0,
            });
        let shadow_masked_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("directional shadow masked"),
                bind_group_layouts: &[Some(&shadow_globals_layout), Some(&material_layout)],
                immediate_size: 0,
            });
        let shadow_bias_state = wgpu::DepthBiasState {
            constant: 2,
            slope_scale: 1.75,
            clamp: 0.0,
        };
        let shadow_opaque_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("directional shadow opaque"),
                layout: Some(&shadow_opaque_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_shader,
                    entry_point: Some("vs_shadow_opaque"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![
                                3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
                            ],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: FRONT_FACE,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: shadow_bias_state,
                }),
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            });
        let shadow_masked_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("directional shadow masked"),
                layout: Some(&shadow_masked_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_shader,
                    entry_point: Some("vs_shadow_masked"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &[
                                wgpu::VertexAttribute {
                                    format: wgpu::VertexFormat::Float32x3,
                                    offset: 0,
                                    shader_location: 0,
                                },
                                wgpu::VertexAttribute {
                                    format: wgpu::VertexFormat::Float32x2,
                                    offset: 24,
                                    shader_location: 2,
                                },
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![
                                3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
                            ],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: FRONT_FACE,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: shadow_bias_state,
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shadow_shader,
                    entry_point: Some("fs_shadow_masked"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: None,
            });
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("directional shadow pcf"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let depth_fullscreen_layout = |label: &str| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    uniform(1, wgpu::ShaderStages::FRAGMENT),
                ],
            })
        };
        let edge_apply_layout = depth_fullscreen_layout("pre-fog edge apply");
        let edge_apply_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pre-fog edge apply"),
            bind_group_layouts: &[Some(&edge_apply_layout)],
            immediate_size: 0,
        });
        let edge_apply_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pre-fog edge apply shader"),
            source: wgpu::ShaderSource::Wgsl(EDGE_APPLY_SHADER.into()),
        });
        let edge_apply_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("pre-fog edge apply"),
            layout: Some(&edge_apply_pl),
            vertex: wgpu::VertexState {
                module: &edge_apply_shader,
                entry_point: Some("vs_edge_apply"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &edge_apply_shader,
                entry_point: Some("fs_edge_apply"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_HDR_FORMAT,
                    // Exact BL2 EdgeApply multiplicative blend: Dst.rgb = Src.rgb * Dst.rgb, Dst.a = Dst.a.
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::Src,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let height_fog_layout = depth_fullscreen_layout("fullscreen height fog");
        let height_fog_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fullscreen height fog"),
            bind_group_layouts: &[Some(&height_fog_layout)],
            immediate_size: 0,
        });
        let height_fog_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fullscreen height fog shader"),
            source: wgpu::ShaderSource::Wgsl(HEIGHT_FOG_SHADER.into()),
        });
        let height_fog_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fullscreen height fog"),
            layout: Some(&height_fog_pl),
            vertex: wgpu::VertexState {
                module: &height_fog_shader,
                entry_point: Some("vs_height_fog"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &height_fog_shader,
                entry_point: Some("fs_height_fog"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_HDR_FORMAT,
                    // Exact UE3 HeightFog blend: Dst.rgb = Src.rgb (inscatter) + Dst.rgb * Src.a (T_total).
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::SrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let light_attenuation_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("screen-space light attenuation"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                        count: None,
                    },
                    uniform(3, wgpu::ShaderStages::FRAGMENT),
                ],
            });
        let light_attenuation_pl =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("screen-space light attenuation"),
                bind_group_layouts: &[Some(&light_attenuation_layout)],
                immediate_size: 0,
            });
        let light_attenuation_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("screen-space light attenuation shader"),
            source: wgpu::ShaderSource::Wgsl(LIGHT_ATTENUATION_SHADER.into()),
        });
        let light_attenuation_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("screen-space light attenuation"),
                layout: Some(&light_attenuation_pl),
                vertex: wgpu::VertexState {
                    module: &light_attenuation_shader,
                    entry_point: Some("vs_light_attenuation"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &light_attenuation_shader,
                    entry_point: Some("fs_light_attenuation"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        let scene_copy_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("scene color/depth copy"),
                entries: &[
                    texture_entry(0),
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    uniform(2, wgpu::ShaderStages::FRAGMENT),
                ],
            });
        let scene_copy_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene color/depth copy"),
            bind_group_layouts: &[Some(&scene_copy_layout)],
            immediate_size: 0,
        });
        let scene_copy_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene color/depth copy shader"),
            source: wgpu::ShaderSource::Wgsl(SCENE_COPY_SHADER.into()),
        });
        let scene_copy_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scene color/depth copy"),
            layout: Some(&scene_copy_pl),
            vertex: wgpu::VertexState {
                module: &scene_copy_shader,
                entry_point: Some("vs_scene_copy"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &scene_copy_shader,
                entry_point: Some("fs_scene_copy"),
                compilation_options: Default::default(),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("material"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let clamp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("clamp linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let make_uv_sampler = |u: wgpu::AddressMode, v: wgpu::AddressMode| {
            let aniso: u16 = if u == wgpu::AddressMode::Repeat && v == wgpu::AddressMode::Repeat { 8 } else { 1 };
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("sm3 uv address sampler"),
                address_mode_u: u,
                address_mode_v: v,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: aniso,
                ..Default::default()
            })
        };
        let samplers_uv = [
            sampler.clone(),
            make_uv_sampler(wgpu::AddressMode::Repeat, wgpu::AddressMode::ClampToEdge),
            make_uv_sampler(wgpu::AddressMode::Repeat, wgpu::AddressMode::MirrorRepeat),
            make_uv_sampler(wgpu::AddressMode::ClampToEdge, wgpu::AddressMode::Repeat),
            clamp_sampler.clone(),
            make_uv_sampler(
                wgpu::AddressMode::ClampToEdge,
                wgpu::AddressMode::MirrorRepeat,
            ),
            make_uv_sampler(wgpu::AddressMode::MirrorRepeat, wgpu::AddressMode::Repeat),
            make_uv_sampler(
                wgpu::AddressMode::MirrorRepeat,
                wgpu::AddressMode::ClampToEdge,
            ),
            make_uv_sampler(
                wgpu::AddressMode::MirrorRepeat,
                wgpu::AddressMode::MirrorRepeat,
            ),
        ];
        // Share deduplicated 1x1 fallback textures per device (`white_linear` serves both specular
        // neutral fallback and fully-lit shadow fallback).
        let grey =
            upload_rgba(device, queue, &[(1, 1, &GREY[..])], true).create_view(&Default::default());
        let white = upload_rgba(device, queue, &[(1, 1, &[255, 255, 255, 255][..])], true)
            .create_view(&Default::default());
        let white_linear = upload_rgba(device, queue, &[(1, 1, &[255, 255, 255, 255][..])], false)
            .create_view(&Default::default());
        let black_srgb = upload_rgba(device, queue, &[(1, 1, &[0, 0, 0, 255][..])], true)
            .create_view(&Default::default());
        let black_linear = upload_rgba(device, queue, &[(1, 1, &[0, 0, 0, 255][..])], false)
            .create_view(&Default::default());
        let flat_normal = upload_rgba(device, queue, &[(1, 1, &FLAT_NORMAL[..])], false)
            .create_view(&Default::default());
        let default_lighting = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lighting"),
            layout: &lighting_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&black_linear),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&black_linear),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&white_linear),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&clamp_sampler),
                },
            ],
        });
        Self {
            device: device.clone(),
            shader,
            globals_layout,
            material_layout,
            lighting_layout,
            layout,
            depth_prepass_layout,
            shadow_globals_layout,
            shadow_opaque_pipeline,
            shadow_masked_pipeline,
            edge_apply_layout,
            edge_apply_pipeline,
            height_fog_layout,
            height_fog_pipeline,
            light_attenuation_layout,
            light_attenuation_pipeline,
            scene_copy_layout,
            scene_copy_pipeline,
            shadow_sampler,
            sampler,
            clamp_sampler,
            samplers_uv,
            grey,
            white,
            white_linear,
            black_srgb,
            flat_normal,
            default_lighting,
            pipelines: Mutex::new(DetMap::new()),
            depth_prepass_pipelines: Mutex::new(DetMap::new()),
            sm3_dynamic_lights_pipelines: Mutex::new(DetMap::new()),
            #[cfg(test)]
            shader_module_compiles: AtomicUsize::new(shader_compiles),
            #[cfg(test)]
            render_pipeline_compiles: AtomicUsize::new(0),
        }
    }

    pub(super) fn get_sm3_dynamic_lights_pipeline(
        &self,
        two_sided: bool,
        mirrored: bool,
    ) -> wgpu::RenderPipeline {
        let key = (two_sided, mirrored);
        {
            let guard = self
                .sm3_dynamic_lights_pipelines
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(p) = guard.get(&key) {
                return p.clone();
            }
        }
        let front_face = if mirrored {
            MIRRORED_FRONT_FACE
        } else {
            FRONT_FACE
        };
        let cull_mode = (!two_sided).then_some(wgpu::Face::Back);
        let built = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("sm3 additive dynamic lights"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![
                                0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 10 => Float32x2
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![
                                3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
                                7 => Float32x4, 8 => Float32x4, 9 => Float32x4,
                                11 => Float32x4, 12 => Float32x4, 13 => Float32x4, 14 => Float32x4
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_LIGHT_BYTES,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![15 => Uint32x4],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face,
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Equal),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_sm3_dynamic_lights"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent::OVER,
                        }),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        let mut guard = self
            .sm3_dynamic_lights_pipelines
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.entry(key).or_insert_with(|| built.clone()).clone()
    }

    pub(super) fn build_depth_prepass_pipeline(&self, two_sided: bool, mirrored: bool) -> wgpu::RenderPipeline {
        RENDER_PIPELINE_COMPILES.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        self.render_pipeline_compiles.fetch_add(1, Ordering::Relaxed);
        self.build_depth_prepass_pipeline_with_module(&self.device, &self.shader, two_sided, mirrored)
    }

    pub(super) fn build_depth_prepass_pipeline_with_module(
        &self,
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        two_sided: bool,
        mirrored: bool,
    ) -> wgpu::RenderPipeline {
        let front_face = if mirrored {
            MIRRORED_FRONT_FACE
        } else {
            FRONT_FACE
        };
        let cull_mode = (!two_sided).then_some(wgpu::Face::Back);
        device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scene depth prepass"),
                layout: Some(&self.depth_prepass_layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_depth_prepass"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![
                                3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
                            ],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face,
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            })
    }

    pub(super) fn build_scene_pipeline(
        &self,
        pass: Pass,
        two_sided: bool,
        mirrored: bool,
    ) -> wgpu::RenderPipeline {
        RENDER_PIPELINE_COMPILES.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        self.render_pipeline_compiles.fetch_add(1, Ordering::Relaxed);
        self.build_scene_pipeline_with_module(&self.device, &self.shader, pass, two_sided, mirrored)
    }

    pub(super) fn build_scene_pipeline_with_module(
        &self,
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        pass: Pass,
        two_sided: bool,
        mirrored: bool,
    ) -> wgpu::RenderPipeline {
        let front_face = if mirrored {
            MIRRORED_FRONT_FACE
        } else {
            FRONT_FACE
        };
        let cull_mode = (!two_sided && pass != Pass::Sky).then_some(wgpu::Face::Back);
        let blend = match pass {
            Pass::Sky | Pass::Opaque | Pass::Masked => wgpu::BlendState::REPLACE,
            Pass::Translucent => wgpu::BlendState::ALPHA_BLENDING,
            Pass::Additive => wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            },
            Pass::Modulate => wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Dst,
                    dst_factor: wgpu::BlendFactor::Zero,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            },
        };
        let (write, compare) = match pass {
            Pass::Opaque => (false, wgpu::CompareFunction::Equal),
            Pass::Masked => (true, wgpu::CompareFunction::GreaterEqual),
            Pass::Sky => (false, wgpu::CompareFunction::Always),
            _ => (false, wgpu::CompareFunction::GreaterEqual),
        };
        device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scene"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![
                                0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 10 => Float32x2
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![
                                3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
                                7 => Float32x4, 8 => Float32x4, 9 => Float32x4,
                                11 => Float32x4, 12 => Float32x4, 13 => Float32x4, 14 => Float32x4
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_LIGHT_BYTES,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![15 => Uint32x4],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face,
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(write),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
    }
}

/// Byte sub-range within one merged GPU arena buffer.
#[derive(Clone)]
pub(super) struct ArenaSlice {
    pub(super) arena: usize,
    pub(super) range: std::ops::Range<u64>,
}

pub(super) struct GpuMesh {
    pub(super) vertices: ArenaSlice,
    pub(super) indices: ArenaSlice,
}

/// One pending texture queued for parallel CPU staging and batched single-submit GPU upload.
pub(super) struct PendingTextureUpload {
    pub(super) tex_id: usize,
    pub(super) tex: CachedGpuTexture,
    pub(super) srgb: bool,
    pub(super) luma_as_alpha: bool,
    pub(super) need_alpha_check: bool,
}

pub(super) struct StagedMipCopy {
    pub(super) mip_level: u32,
    pub(super) rel_offset: usize,
    pub(super) bytes_per_row: u32,
    pub(super) rows_per_image: u32,
    pub(super) copy_width: u32,
    pub(super) copy_height: u32,
}

pub(super) struct StagedTexture {
    pub(super) tex_id: usize,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) mip_level_count: u32,
    pub(super) format: wgpu::TextureFormat,
    pub(super) opaque: bool,
    pub(super) raw_upload_bytes: u64,
    pub(super) staged_bytes: Vec<u8>,
    pub(super) mip_copies: Vec<StagedMipCopy>,
}

pub(super) fn checked_align_up_usize(value: usize, align: usize) -> Option<usize> {
    if align <= 1 {
        return Some(value);
    }
    if align.is_power_of_two() {
        let mask = align - 1;
        value.checked_add(mask).map(|v| v & !mask)
    } else {
        let rem = value % align;
        if rem == 0 {
            Some(value)
        } else {
            value.checked_add(align - rem)
        }
    }
}

pub(super) fn stage_one_texture(job: PendingTextureUpload, supports_bc: bool) -> Option<StagedTexture> {
    let PendingTextureUpload {
        tex_id,
        tex,
        srgb,
        luma_as_alpha,
        need_alpha_check,
    } = job;
    let first = tex.mips.first()?;
    let (base_w, base_h) = (first.width, first.height);
    if base_w == 0 || base_h == 0 {
        return None;
    }
    let can_bc = supports_bc
        && !luma_as_alpha
        && matches!(tex.format, CachedTextureFormat::Bc1 | CachedTextureFormat::Bc3)
        && base_w >= 4
        && base_h >= 4
        && base_w % 4 == 0
        && base_h % 4 == 0;
    let align_bpr = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;

    if can_bc {
        let cf = match tex.format {
            CachedTextureFormat::Bc1 => CompressedFormat::Bc1,
            CachedTextureFormat::Bc3 => CompressedFormat::Bc3,
            CachedTextureFormat::Rgba8 => return None,
        };
        let wgpu_format = wgpu_bc_format(cf, srgb)?;
        let block_bytes = cf.block_bytes();
        let opaque = if !need_alpha_check {
            false
        } else if let Some(cached_opaque) = tex.opaque {
            cached_opaque
        } else {
            cf.has_alpha_below_255(&first.data, first.width, first.height)
                .is_ok_and(|has| !has)
        };
        let mut raw_upload_bytes = 0u64;
        let mut total_staged = 0usize;
        for mip in &tex.mips {
            if mip.width == 0 || mip.height == 0 {
                return None;
            }
            let expected = cf.expected_bytes(mip.width, mip.height).ok()?;
            if mip.data.len() != expected {
                return None;
            }
            raw_upload_bytes = raw_upload_bytes.checked_add(mip.data.len() as u64)?;
            let blocks_x = mip.width.div_ceil(4) as usize;
            let blocks_y = mip.height.div_ceil(4) as usize;
            let unpadded_bpr = blocks_x.checked_mul(block_bytes)?;
            let padded_bpr = checked_align_up_usize(unpadded_bpr, align_bpr)?;
            let mip_staged = padded_bpr.checked_mul(blocks_y)?;
            total_staged = checked_align_up_usize(total_staged, STAGING_OFFSET_ALIGN)?
                .checked_add(mip_staged)?;
        }
        let mut staged_bytes = Vec::with_capacity(total_staged);
        let mut mip_copies = Vec::with_capacity(tex.mips.len());
        for (level, mip) in tex.mips.iter().enumerate() {
            let aligned_off = checked_align_up_usize(staged_bytes.len(), STAGING_OFFSET_ALIGN)?;
            staged_bytes.resize(aligned_off, 0u8);
            let blocks_x = mip.width.div_ceil(4) as usize;
            let blocks_y = mip.height.div_ceil(4) as usize;
            let unpadded_bpr = blocks_x.checked_mul(block_bytes)?;
            let padded_bpr = checked_align_up_usize(unpadded_bpr, align_bpr)?;
            if unpadded_bpr == padded_bpr {
                staged_bytes.extend_from_slice(&mip.data);
            } else {
                let row_pad = padded_bpr.checked_sub(unpadded_bpr)?;
                for row in 0..blocks_y {
                    let src_start = row.checked_mul(unpadded_bpr)?;
                    let src_end = src_start.checked_add(unpadded_bpr)?;
                    staged_bytes.extend_from_slice(mip.data.get(src_start..src_end)?);
                    staged_bytes.resize(staged_bytes.len().checked_add(row_pad)?, 0u8);
                }
            }
            mip_copies.push(StagedMipCopy {
                mip_level: u32::try_from(level).ok()?,
                rel_offset: aligned_off,
                bytes_per_row: u32::try_from(padded_bpr).ok()?,
                rows_per_image: u32::try_from(blocks_y).ok()?,
                copy_width: u32::try_from(blocks_x).ok()?.checked_mul(4)?,
                copy_height: u32::try_from(blocks_y).ok()?.checked_mul(4)?,
            });
        }
        return Some(StagedTexture {
            tex_id,
            width: base_w,
            height: base_h,
            mip_level_count: u32::try_from(tex.mips.len()).ok()?,
            format: wgpu_format,
            opaque,
            raw_upload_bytes,
            staged_bytes,
            mip_copies,
        });
    }

    // RGBA8 path (native RGBA8, non-BC GPU fallback decode from BC1/BC3, or `luma_as_alpha`).
    let mut rgba_mips: Vec<(u32, u32, Vec<u8>)> = Vec::with_capacity(tex.mips.len());
    for mip in tex.mips {
        if mip.width == 0 || mip.height == 0 {
            return None;
        }
        let mut rgba = match tex.format {
            CachedTextureFormat::Rgba8 => {
                CachedGpuTexture::validate_rgba_len(mip.width, mip.height, mip.data.len())?;
                mip.data
            }
            CachedTextureFormat::Bc1 => {
                CompressedFormat::Bc1.decode_rgba(&mip.data, mip.width, mip.height).ok()?
            }
            CachedTextureFormat::Bc3 => {
                CompressedFormat::Bc3.decode_rgba(&mip.data, mip.width, mip.height).ok()?
            }
        };
        if luma_as_alpha {
            for px in rgba.chunks_exact_mut(4) {
                let peak = px[0].max(px[1]).max(px[2]);
                let soft_a = (f32::from(peak) * 0.65).round().clamp(0.0, 255.0) as u8;
                px[0] = 255;
                px[1] = 255;
                px[2] = 255;
                px[3] = soft_a;
            }
        }
        rgba_mips.push((mip.width, mip.height, rgba));
    }
    let opaque = if luma_as_alpha || !need_alpha_check {
        false
    } else if let Some(cached_opaque) = tex.opaque {
        cached_opaque
    } else {
        rgba_mips
            .first()
            .is_some_and(|(_, _, rgba)| rgba.chunks_exact(4).all(|p| p[3] == 255))
    };
    let mut raw_upload_bytes = 0u64;
    let mut total_staged = 0usize;
    for (w, h, rgba) in &rgba_mips {
        raw_upload_bytes = raw_upload_bytes.checked_add(rgba.len() as u64)?;
        let unpadded_bpr = (*w as usize).checked_mul(4)?;
        let padded_bpr = checked_align_up_usize(unpadded_bpr, align_bpr)?;
        let mip_staged = padded_bpr.checked_mul(*h as usize)?;
        total_staged = checked_align_up_usize(total_staged, STAGING_OFFSET_ALIGN)?
            .checked_add(mip_staged)?;
    }
    let mut staged_bytes = Vec::with_capacity(total_staged);
    let mut mip_copies = Vec::with_capacity(rgba_mips.len());
    for (level, (w, h, rgba)) in rgba_mips.into_iter().enumerate() {
        let aligned_off = checked_align_up_usize(staged_bytes.len(), STAGING_OFFSET_ALIGN)?;
        staged_bytes.resize(aligned_off, 0u8);
        let unpadded_bpr = (w as usize).checked_mul(4)?;
        let padded_bpr = checked_align_up_usize(unpadded_bpr, align_bpr)?;
        if unpadded_bpr == padded_bpr {
            staged_bytes.extend_from_slice(&rgba);
        } else {
            let row_pad = padded_bpr.checked_sub(unpadded_bpr)?;
            for row in 0..(h as usize) {
                let src_start = row.checked_mul(unpadded_bpr)?;
                let src_end = src_start.checked_add(unpadded_bpr)?;
                staged_bytes.extend_from_slice(rgba.get(src_start..src_end)?);
                staged_bytes.resize(staged_bytes.len().checked_add(row_pad)?, 0u8);
            }
        }
        mip_copies.push(StagedMipCopy {
            mip_level: u32::try_from(level).ok()?,
            rel_offset: aligned_off,
            bytes_per_row: u32::try_from(padded_bpr).ok()?,
            rows_per_image: h,
            copy_width: w,
            copy_height: h,
        });
    }
    let format = if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    Some(StagedTexture {
        tex_id,
        width: base_w,
        height: base_h,
        mip_level_count: u32::try_from(mip_copies.len()).ok()?,
        format,
        opaque,
        raw_upload_bytes,
        staged_bytes,
        mip_copies,
    })
}

/// Stages a batch of pending textures across CPU cores in parallel (`std::thread::scope`) and
/// uploads them via batched `copy_buffer_to_texture` staging chunks (1 staging buffer + 1 command
/// encoder submit per chunk instead of 1 staging buffer per mip level).
pub(super) fn flush_texture_batch(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    supports_bc: bool,
    max_buffer: u64,
    pending: &mut Vec<PendingTextureUpload>,
    finished_views: &mut [Option<(wgpu::TextureView, bool)>],
    upload: &mut UploadStats,
) {
    if pending.is_empty() {
        return;
    }
    let batch = std::mem::take(pending);
    let staged_list: Vec<Option<StagedTexture>> = if batch.len() >= 2 {
        let worker_count = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(4)
            .clamp(1, 8)
            .min(batch.len());
        let mut results: Vec<Option<StagedTexture>> = (0..batch.len()).map(|_| None).collect();
        let chunk_size = batch.len().div_ceil(worker_count);
        let mut jobs_iter = batch.into_iter();
        let mut job_chunks: Vec<Vec<PendingTextureUpload>> = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let chunk: Vec<_> = jobs_iter.by_ref().take(chunk_size).collect();
            if !chunk.is_empty() {
                job_chunks.push(chunk);
            }
        }
        std::thread::scope(|scope| {
            let mut rest = results.as_mut_slice();
            for chunk in job_chunks {
                let (out_slice, tail) = rest.split_at_mut(chunk.len());
                rest = tail;
                scope.spawn(move || {
                    for (slot, job) in out_slice.iter_mut().zip(chunk.into_iter()) {
                        *slot = stage_one_texture(job, supports_bc);
                    }
                });
            }
        });
        results
    } else {
        batch
            .into_iter()
            .map(|job| stage_one_texture(job, supports_bc))
            .collect()
    };

    let staged_ok: Vec<StagedTexture> = staged_list.into_iter().flatten().collect();
    if staged_ok.is_empty() {
        return;
    }

    let upload_direct_write_texture = |item: &StagedTexture,
                                       finished_views: &mut [Option<(wgpu::TextureView, bool)>],
                                       upload: &mut UploadStats| {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene texture"),
            size: wgpu::Extent3d {
                width: item.width,
                height: item.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: item.mip_level_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: item.format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for mc in &item.mip_copies {
            let Some(mip_bytes) = (mc.bytes_per_row as usize).checked_mul(mc.rows_per_image as usize) else {
                return;
            };
            let Some(end) = mc.rel_offset.checked_add(mip_bytes) else {
                return;
            };
            let Some(slice) = item.staged_bytes.get(mc.rel_offset..end) else {
                return;
            };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: mc.mip_level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                slice,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(mc.bytes_per_row),
                    rows_per_image: Some(mc.rows_per_image),
                },
                wgpu::Extent3d {
                    width: mc.copy_width,
                    height: mc.copy_height,
                    depth_or_array_layers: 1,
                },
            );
        }
        upload.texture_bytes = upload.texture_bytes.saturating_add(item.raw_upload_bytes);
        upload.textures += 1;
        if let Some(slot) = finished_views.get_mut(item.tex_id) {
            *slot = Some((texture.create_view(&Default::default()), item.opaque));
        }
    };

    let chunk_limit = max_buffer.min(TEXTURE_STAGING_BATCH_BYTES as u64) as usize;
    let mut idx = 0usize;
    while idx < staged_ok.len() {
        // Group consecutive staged textures whose combined aligned bytes fit inside `chunk_limit`.
        let start = idx;
        let mut total_bytes = 0usize;
        let mut offsets = Vec::new();
        while idx < staged_ok.len() {
            let item = &staged_ok[idx];
            let Some(aligned_base) = checked_align_up_usize(total_bytes, STAGING_OFFSET_ALIGN) else {
                break;
            };
            let Some(next_total) = aligned_base.checked_add(item.staged_bytes.len()) else {
                break;
            };
            if !offsets.is_empty() && next_total > chunk_limit {
                break;
            }
            if offsets.is_empty() && ((next_total as u64) > max_buffer || max_buffer < 4) {
                // Single texture exceeds max_buffer_size; fall back cleanly to queue.write_texture per mip.
                upload_direct_write_texture(item, finished_views, upload);
                idx += 1;
                break;
            }
            offsets.push(aligned_base);
            total_bytes = next_total;
            idx += 1;
        }
        if offsets.is_empty() {
            if idx == start {
                upload_direct_write_texture(&staged_ok[idx], finished_views, upload);
                idx += 1;
            }
            continue;
        }
        let Some(buf_size_usize) =
            checked_align_up_usize(total_bytes.max(4), wgpu::COPY_BUFFER_ALIGNMENT as usize)
        else {
            for item in &staged_ok[start..start + offsets.len()] {
                upload_direct_write_texture(item, finished_views, upload);
            }
            continue;
        };
        let buf_size = buf_size_usize as u64;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("texture upload staging"),
            size: buf_size,
            usage: wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        });
        let mapped_ok = {
            if let Ok(mut mapped) = staging.get_mapped_range_mut(..) {
                let mut ok = true;
                for (item, &base) in staged_ok[start..start + offsets.len()].iter().zip(&offsets) {
                    if let Some(end) = base.checked_add(item.staged_bytes.len())
                        && end <= buf_size_usize
                    {
                        mapped.slice(base..end).copy_from_slice(&item.staged_bytes);
                    } else {
                        ok = false;
                        break;
                    }
                }
                ok
            } else {
                false
            }
        };
        staging.unmap();
        if !mapped_ok {
            for item in &staged_ok[start..start + offsets.len()] {
                upload_direct_write_texture(item, finished_views, upload);
            }
            continue;
        }

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("batched texture upload"),
        });
        for (item, &base) in staged_ok[start..start + offsets.len()].iter().zip(&offsets) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("scene texture"),
                size: wgpu::Extent3d {
                    width: item.width,
                    height: item.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: item.mip_level_count,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: item.format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            for mc in &item.mip_copies {
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: &staging,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: (base.saturating_add(mc.rel_offset)) as u64,
                            bytes_per_row: Some(mc.bytes_per_row),
                            rows_per_image: Some(mc.rows_per_image),
                        },
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: mc.mip_level,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: mc.copy_width,
                        height: mc.copy_height,
                        depth_or_array_layers: 1,
                    },
                );
            }
            upload.texture_bytes = upload.texture_bytes.saturating_add(item.raw_upload_bytes);
            upload.textures += 1;
            if let Some(slot) = finished_views.get_mut(item.tex_id) {
                *slot = Some((texture.create_view(&Default::default()), item.opaque));
            }
        }
        queue.submit([encoder.finish()]);
    }
}

/// Decodes and uploads a cooked UE3 `Engine.TextureCube` from its 6 face `Texture2D` paths
/// (`[+X, -X, +Y, -Y, +Z, -Z]`) into a real `wgpu::TextureViewDimension::Cube` GPU texture (with
/// mipmaps when present, bounded to `max_dimension.min(512)` per face). Returns `None` cleanly
/// if any face is missing or fails validation so callers fall back to `FallbackCube`.
pub(super) fn upload_cube_texture<F>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    faces: &[String; 6],
    srgb: bool,
    max_dimension: u32,
    supports_bc: bool,
    textures: &mut F,
) -> Option<wgpu::TextureView>
where
    F: FnMut(&str) -> Result<GpuTexture, String> + ?Sized,
{
    let cube_max_dim = max_dimension.min(512).max(1);
    let mut cached_faces: Vec<CachedGpuTexture> = Vec::with_capacity(6);
    for face_path in faces {
        let gpu_tex = textures(face_path).ok()?;
        let (cached, _) = CachedGpuTexture::from_gpu_texture(gpu_tex, cube_max_dim, supports_bc)?;
        if cached.mips.is_empty() {
            return None;
        }
        cached_faces.push(cached);
    }
    upload_cached_cube_texture(device, queue, &cached_faces, srgb, cube_max_dim, supports_bc)
}

pub(super) fn upload_cached_cube_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cached_faces: &[CachedGpuTexture],
    srgb: bool,
    cube_max_dim: u32,
    supports_bc: bool,
) -> Option<wgpu::TextureView> {
    if cached_faces.len() != 6 || cached_faces.iter().any(|f| f.mips.is_empty()) {
        return None;
    }

    let first = cached_faces.first()?;
    let first_mip = first.mips.first()?;
    let first_fmt = first.format;
    let first_w = first_mip.width;
    let first_h = first_mip.height;
    let uniform_square = first_w > 0
        && first_w == first_h
        && first_w <= cube_max_dim
        && cached_faces.iter().all(|f| {
            f.format == first_fmt
                && f.mips
                    .first()
                    .is_some_and(|m| m.width == first_w && m.height == first_h)
        });
    if !uniform_square {
        return None;
    }

    let bc_fast_path = supports_bc
        && matches!(first_fmt, CachedTextureFormat::Bc1 | CachedTextureFormat::Bc3)
        && first_w % 4 == 0
        && first_h % 4 == 0;

    if bc_fast_path {
        let block_bytes = match first_fmt {
            CachedTextureFormat::Bc1 => 8usize,
            CachedTextureFormat::Bc3 => 16usize,
            CachedTextureFormat::Rgba8 => return None,
        };
        let min_mips = cached_faces.iter().map(|f| f.mips.len()).min().unwrap_or(0);
        let mut usable_mips = 0usize;
        let mut expected_w = first_w;
        let mut expected_h = first_h;
        for m in 0..min_mips {
            let Some(m0) = first.mips.get(m) else {
                break;
            };
            let mw = m0.width;
            let mh = m0.height;
            if mw != expected_w || mh != expected_h || mw < 4 || mh < 4 || mw != mh || mw % 4 != 0 {
                break;
            }
            let Some(expected_len) = ((mw as usize) / 4)
                .checked_mul((mh as usize) / 4)
                .and_then(|blocks| blocks.checked_mul(block_bytes))
            else {
                break;
            };
            if cached_faces.iter().all(|f| {
                f.mips
                    .get(m)
                    .is_some_and(|fm| fm.width == mw && fm.height == mh && fm.data.len() == expected_len)
            }) {
                usable_mips += 1;
                expected_w = (mw / 2).max(1);
                expected_h = (mh / 2).max(1);
            } else {
                break;
            }
        }
        if usable_mips > 0 {
            let wgpu_fmt = match (first_fmt, srgb) {
                (CachedTextureFormat::Bc1, true) => wgpu::TextureFormat::Bc1RgbaUnormSrgb,
                (CachedTextureFormat::Bc1, false) => wgpu::TextureFormat::Bc1RgbaUnorm,
                (CachedTextureFormat::Bc3, true) => wgpu::TextureFormat::Bc3RgbaUnormSrgb,
                (CachedTextureFormat::Bc3, false) => wgpu::TextureFormat::Bc3RgbaUnorm,
                (CachedTextureFormat::Rgba8, _) => return None,
            };
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("sm3 cooked cube (bc)"),
                size: wgpu::Extent3d {
                    width: first_w,
                    height: first_h,
                    depth_or_array_layers: 6,
                },
                mip_level_count: usable_mips as u32,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu_fmt,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            for (layer, face) in cached_faces.iter().enumerate() {
                for (mip_idx, mip) in face.mips.iter().take(usable_mips).enumerate() {
                    let blocks_x = (mip.width as usize) / 4;
                    let blocks_y = (mip.height as usize) / 4;
                    queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &tex,
                            mip_level: mip_idx as u32,
                            origin: wgpu::Origin3d {
                                x: 0,
                                y: 0,
                                z: layer as u32,
                            },
                            aspect: wgpu::TextureAspect::All,
                        },
                        &mip.data,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some((blocks_x * block_bytes) as u32),
                            rows_per_image: Some(blocks_y as u32),
                        },
                        wgpu::Extent3d {
                            width: mip.width,
                            height: mip.height,
                            depth_or_array_layers: 1,
                        },
                    );
                }
            }
            let view = tex.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::Cube),
                ..Default::default()
            });
            if crate::executor::block_on(scope.pop()).is_none() {
                return Some(view);
            }
        }
    }

    // RGBA8 fallback path (handles non-BC adapters, RGBA8 cooked cubes, or non-4-aligned square faces).
    // `uniform_square` was enforced above, so faces are never silently resampled.
    let decode_face_mip_rgba = |face: &CachedGpuTexture, mip_idx: usize| -> Option<(u32, u32, Vec<u8>)> {
        let mip = face.mips.get(mip_idx)?;
        let rgba = match face.format {
            CachedTextureFormat::Rgba8 => {
                CachedGpuTexture::validate_rgba_len(mip.width, mip.height, mip.data.len())?;
                mip.data.clone()
            }
            CachedTextureFormat::Bc1 => {
                CompressedFormat::Bc1.decode_rgba(&mip.data, mip.width, mip.height).ok()?
            }
            CachedTextureFormat::Bc3 => {
                CompressedFormat::Bc3.decode_rgba(&mip.data, mip.width, mip.height).ok()?
            }
        };
        Some((mip.width, mip.height, rgba))
    };

    let side = first_w;
    if side == 0 || side > cube_max_dim {
        return None;
    }

    let mut rgba_faces: Vec<Vec<u8>> = Vec::with_capacity(6);
    for face in cached_faces {
        let (fw, fh, rgba) = decode_face_mip_rgba(face, 0)?;
        if fw != side || fh != side {
            return None;
        }
        rgba_faces.push(rgba);
    }

    let wgpu_fmt = if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sm3 cooked cube (rgba8)"),
        size: wgpu::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 6,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu_fmt,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let rgba_bpr = side.checked_mul(4)?;
    for (layer, pixels) in rgba_faces.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer as u32,
                },
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(rgba_bpr),
                rows_per_image: Some(side),
            },
            wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            },
        );
    }
    let view = tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    });
    if crate::executor::block_on(scope.pop()).is_none() {
        Some(view)
    } else {
        None
    }
}

pub(super) struct ArenaPlacement {
    pub(super) item_idx: usize,
    pub(super) offset: usize,
    pub(super) len: usize,
}

pub(super) struct ArenaChunkPlan {
    pub(super) total_bytes: usize,
    pub(super) placements: Vec<ArenaPlacement>,
}

/// Plans deterministic 16-byte-aligned byte slices across one or more arena chunks bounded by
/// `chunk_limit` (always `<= max_buffer`).
pub(super) fn plan_arena_chunks(
    lengths: &[usize],
    chunk_limit: u64,
) -> (Vec<ArenaChunkPlan>, Vec<ArenaSlice>) {
    let limit = usize::try_from(chunk_limit).unwrap_or(usize::MAX).max(16);
    let mut chunks: Vec<ArenaChunkPlan> = Vec::new();
    let mut slices: Vec<ArenaSlice> = Vec::with_capacity(lengths.len());
    for (item_idx, &len) in lengths.iter().enumerate() {
        if len == 0 {
            slices.push(ArenaSlice {
                arena: 0,
                range: 0..0,
            });
            continue;
        }
        let need_new = match chunks.last() {
            None => true,
            Some(last) => checked_align_up_usize(last.total_bytes, ARENA_SLICE_ALIGN as usize)
                .and_then(|off| off.checked_add(len))
                .is_none_or(|end| end > limit),
        };
        if need_new {
            chunks.push(ArenaChunkPlan {
                total_bytes: 0,
                placements: Vec::new(),
            });
        }
        let arena_idx = chunks.len().saturating_sub(1);
        let Some(chunk) = chunks.last_mut() else {
            slices.push(ArenaSlice {
                arena: 0,
                range: 0..0,
            });
            continue;
        };
        let Some(off) = checked_align_up_usize(chunk.total_bytes, ARENA_SLICE_ALIGN as usize) else {
            slices.push(ArenaSlice {
                arena: arena_idx,
                range: 0..0,
            });
            continue;
        };
        let Some(end) = off.checked_add(len) else {
            slices.push(ArenaSlice {
                arena: arena_idx,
                range: 0..0,
            });
            continue;
        };
        chunk.placements.push(ArenaPlacement {
            item_idx,
            offset: off,
            len,
        });
        chunk.total_bytes = end;
        slices.push(ArenaSlice {
            arena: arena_idx,
            range: (off as u64)..(end as u64),
        });
    }
    (chunks, slices)
}

/// Packs one [`ArenaChunkPlan`] in parallel across disjoint mutable sub-slices using
/// `std::thread::scope` (zero `unsafe`, zero intermediate `Vec<u8>` allocations, deterministic
/// byte output).
pub(super) fn pack_arena_chunk_parallel<F>(plan: &ArenaChunkPlan, pack_item: F) -> Vec<u8>
where
    F: Fn(usize, &mut [u8]) + Sync,
{
    let mut buf = vec![0u8; plan.total_bytes];
    if plan.placements.is_empty() {
        return buf;
    }
    let worker_count = if plan.placements.len() >= 8 && plan.total_bytes >= 64 * 1024 {
        std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(4)
            .clamp(1, 8)
            .min(plan.placements.len())
    } else {
        usize::from(true)
    };
    if worker_count <= 1 {
        for p in &plan.placements {
            if let Some(end) = p.offset.checked_add(p.len)
                && let Some(dst) = buf.get_mut(p.offset..end)
            {
                pack_item(p.item_idx, dst);
            }
        }
        return buf;
    }
    let chunk_items = plan.placements.len().div_ceil(worker_count);
    let mut remaining = buf.as_mut_slice();
    let mut base_offset = 0usize;
    let mut tasks: Vec<(usize, &mut [u8], &[ArenaPlacement])> = Vec::with_capacity(worker_count);
    for group in plan.placements.chunks(chunk_items) {
        let group_end = group
            .last()
            .and_then(|p| p.offset.checked_add(p.len))
            .unwrap_or(base_offset)
            .min(plan.total_bytes);
        let take = group_end.saturating_sub(base_offset).min(remaining.len());
        let (head, tail) = remaining.split_at_mut(take);
        tasks.push((base_offset, head, group));
        remaining = tail;
        base_offset = base_offset.saturating_add(take);
    }
    std::thread::scope(|scope| {
        let pack_ref = &pack_item;
        for (slice_base, slice, group) in tasks {
            scope.spawn(move || {
                for p in group {
                    if let Some(rel) = p.offset.checked_sub(slice_base)
                        && let Some(end) = rel.checked_add(p.len)
                        && let Some(dst) = slice.get_mut(rel..end)
                    {
                        pack_ref(p.item_idx, dst);
                    }
                }
            });
        }
    });
    buf
}

pub(super) struct GpuBatch {
    pub(super) key: BatchKey,
    pub(super) pass: Pass,
    pub(super) is_decal: bool,
    pub(super) first_index: u32,
    pub(super) index_count: u32,
    /// Precomputed first instance index (`instance_offset / INSTANCE_BYTES`) avoiding per-draw
    /// 64-bit division in Pass 0/1/2/5 (`UNVERIFIED` host hot-path optimization).
    pub(super) base_instance: u32,
    pub(super) instances: u32,
    /// Pre-resolved bind-group / vertex-light indices avoiding per-draw table lookups.
    pub(super) resolved_material: Option<u32>,
    pub(super) resolved_lighting: Option<u32>,
    pub(super) resolved_vertex_light: Option<u32>,
    /// Original index in [`DrawPlan::batches`], used to resolve dynamic instance slots after pass sorting.
    pub(super) plan_batch_index: usize,
    /// World-space AABB `(min, max)` enclosing all instances of this batch, or `None` when uncullable
    /// (sky batches, dynamic placements, or non-finite coordinates).
    pub(super) bounds: Option<([f32; 3], [f32; 3])>,
    /// Precomputed world-space bounding sphere `(center, radius)` enclosing `bounds`, or `None` when
    /// uncullable (sky batches, dynamic placements, or non-finite coordinates).
    pub(super) bounding_sphere: Option<([f32; 3], f32)>,
    /// Each instance's origin, for the back-to-front order of blended batches.
    pub(super) origins: Vec<[f32; 3]>,
    /// Per-instance world-space AABB for blended batches (aligned with `origins` when `pass.blended()`,
    /// empty for non-blended batches). A `None` entry is uncullable.
    pub(super) instance_bounds: Vec<Option<([f32; 3], [f32; 3])>>,
    /// Precomputed per-instance world-space bounding sphere for blended batches (aligned with
    /// `instance_bounds`, empty for non-blended batches).
    pub(super) instance_spheres: Vec<Option<([f32; 3], f32)>>,
}

/// Camera pose snapshot used to avoid redundant dynamic-light frustum culling and GPU uploads
/// when the camera moves `<= 32 uu` and rotates `<= 3 deg` (**UNVERIFIED** host caching heuristic).
#[derive(Debug, Clone, Copy)]
pub(super) struct LightCullCamera {
    pub(super) eye: [f32; 3],
    pub(super) forward: [f64; 3],
    pub(super) up: [f64; 3],
    pub(super) focal: f64,
}

/// Extracts camera orientation (`forward`, `up`, vertical `focal`) from a `view_proj` matrix
/// built by `frame::perspective_reverse_z*` * `frame::view_matrix`.
pub(super) fn extract_camera_orientation(view_proj: &Mat4, eye: [f32; 3]) -> Option<LightCullCamera> {
    if !view_proj.is_finite() || !eye.iter().all(|c| c.is_finite()) {
        return None;
    }
    let fwd_raw = [
        f64::from(view_proj.cols[0][3]),
        f64::from(view_proj.cols[1][3]),
        f64::from(view_proj.cols[2][3]),
    ];
    let fwd_len_sq = fwd_raw[0] * fwd_raw[0] + fwd_raw[1] * fwd_raw[1] + fwd_raw[2] * fwd_raw[2];
    if !fwd_len_sq.is_finite() || fwd_len_sq <= 1e-12 {
        return None;
    }
    let inv_fwd = 1.0 / sqrt_f64(fwd_len_sq);
    let forward = [fwd_raw[0] * inv_fwd, fwd_raw[1] * inv_fwd, fwd_raw[2] * inv_fwd];

    let up_raw = [
        f64::from(view_proj.cols[0][1]),
        f64::from(view_proj.cols[1][1]),
        f64::from(view_proj.cols[2][1]),
    ];
    let up_len_sq = up_raw[0] * up_raw[0] + up_raw[1] * up_raw[1] + up_raw[2] * up_raw[2];
    if !up_len_sq.is_finite() || up_len_sq <= 1e-12 {
        return None;
    }
    let focal = sqrt_f64(up_len_sq);
    let inv_up = 1.0 / focal;
    let up = [up_raw[0] * inv_up, up_raw[1] * inv_up, up_raw[2] * inv_up];
    if !forward.iter().all(|c| c.is_finite()) || !up.iter().all(|c| c.is_finite()) || !focal.is_finite() {
        return None;
    }
    Some(LightCullCamera {
        eye,
        forward,
        up,
        focal,
    })
}

/// Returns `true` if `curr` moved `> 32 uu`, rotated `> 3 deg`, or changed FOV significantly from `prev`.
pub(super) fn camera_moved_or_rotated(prev: LightCullCamera, curr: LightCullCamera) -> bool {
    let dx = f64::from(curr.eye[0]) - f64::from(prev.eye[0]);
    let dy = f64::from(curr.eye[1]) - f64::from(prev.eye[1]);
    let dz = f64::from(curr.eye[2]) - f64::from(prev.eye[2]);
    let move_sq = dx * dx + dy * dy + dz * dz;
    if !move_sq.is_finite() || move_sq > LIGHT_CULL_MOVE_THRESHOLD_SQ_UU {
        return true;
    }
    let fwd_dot = prev.forward[0] * curr.forward[0]
        + prev.forward[1] * curr.forward[1]
        + prev.forward[2] * curr.forward[2];
    let up_dot = prev.up[0] * curr.up[0] + prev.up[1] * curr.up[1] + prev.up[2] * curr.up[2];
    if !fwd_dot.is_finite()
        || fwd_dot < LIGHT_CULL_ROTATION_COS_THRESHOLD
        || !up_dot.is_finite()
        || up_dot < LIGHT_CULL_ROTATION_COS_THRESHOLD
    {
        return true;
    }
    (curr.focal - prev.focal).abs() > 1e-2
}

/// Cached scene dynamic lights and reusable per-frame culling/packing scratch buffers on [`SceneRenderer`].
pub(super) struct DynamicLightCache {
    pub(super) cached_lights: Vec<DynamicLight>,
    pub(super) visible_indices: Vec<usize>,
    pub(super) pack_scratch: Vec<u8>,
    pub(super) max_dynamic_lights: usize,
    pub(super) dirty: bool,
    pub(super) initialized: bool,
    pub(super) has_encoded_frame: bool,
    pub(super) last_cull_camera: Option<LightCullCamera>,
}

impl DynamicLightCache {
    pub(super) fn new(max_dynamic_lights: usize) -> Self {
        Self {
            cached_lights: Vec::new(),
            visible_indices: Vec::new(),
            pack_scratch: vec![0u8; LIGHTS_BUFFER_BYTES as usize],
            max_dynamic_lights: max_dynamic_lights.min(MAX_DYNAMIC_LIGHTS),
            dirty: false,
            initialized: false,
            has_encoded_frame: false,
            last_cull_camera: None,
        }
    }
}

/// GPU location and template state for one section instance of a dynamic-capable placement.
pub(super) struct DynamicInstanceSlot {
    pub(super) byte_offset: u64,
    pub(super) light_ok: bool,
    pub(super) shadow_ok: bool,
    pub(super) template: Instance,
    /// Unhidden world transform restored when [`SceneRenderer::set_actor_visibility`] sets `visible = true`.
    pub(super) saved_world: Mat4,
    /// Unhidden normal matrix paired with `saved_world`.
    pub(super) saved_normal: [[f32; 3]; 3],
    /// Live visibility flag (`false` renders with a zero-scaled degenerate transform).
    pub(super) visible: bool,
    /// Initial hidden state recorded at scene registration (`bHidden = true` actors start hidden).
    pub(super) initially_hidden: bool,
    /// `true` when `visible` changed since the last GPU instance buffer write.
    pub(super) visibility_dirty: bool,
    pub(super) gpu_batch: Option<usize>,
    pub(super) instance_index: usize,
}

/// Scales `daynight::compute_dominant_lightmap_tod`'s `B^2 / B_lm` output back to linear `B / B_lm`
/// when `sun_brightness > 1.0` so high-sun maps like `Glacial_P` (`B = 3.0`) avoid 3x dominant
/// bounce oversaturation while staying exact for `B <= 1.0` (`UNVERIFIED` live).
pub(super) fn normalize_dominant_lightmap_tod(raw_d_tod: [f32; 3], sun_brightness: f32) -> [f32; 3] {
    let inv_b = if sun_brightness.is_finite() && sun_brightness > 1.0 {
        1.0 / sun_brightness
    } else {
        1.0
    };
    raw_d_tod.map(|c| {
        if c.is_finite() {
            let scaled = c * inv_b;
            if scaled.is_finite() { scaled } else { 0.0 }
        } else {
            0.0
        }
    })
}

/// Evaluates `f` with an ASCII-lowercased view of `key`, using zero heap allocations for keys up
/// to 256 bytes (the hot path for dynamic actor visibility lookups).
pub(super) fn with_ascii_lowercase_key<R>(key: &str, f: impl FnOnce(&str) -> R) -> R {
    if !key.bytes().any(|b| b.is_ascii_uppercase()) {
        return f(key);
    }
    let mut stack = [0u8; 256];
    if key.len() <= stack.len() {
        for (dst, &src) in stack.iter_mut().zip(key.as_bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        if let Ok(lower) = std::str::from_utf8(&stack[..key.len()]) {
            return f(lower);
        }
    }
    let owned = key.to_ascii_lowercase();
    f(&owned)
}

/// Returns `true` when the upper 3x3 linear basis of `m` is degenerate zero-scaled (as written
/// by `DrawPlan` for actor-level `bHidden = true` dynamic `InterpActor` slots).
pub(super) fn is_zero_scaled_world(m: &Mat4) -> bool {
    if !m.is_finite() {
        return true;
    }
    let mut mag_sq = 0.0f32;
    for c in 0..3 {
        for r in 0..3 {
            let v = m.cols[c][r];
            mag_sq += v * v;
        }
    }
    !mag_sq.is_finite() || mag_sq <= 1e-12
}

/// Builds a degenerate zero-scaled matrix preserving `origin` (`cols[3]`) so a hidden dynamic
/// instance collapses to zero area without moving out of its placement cell.
pub(super) fn zero_scaled_world_at(m: &Mat4) -> Mat4 {
    let o = m.cols[3];
    let z = [0.0_f32; 4];
    Mat4 { cols: [z, z, z, [o[0], o[1], o[2], 1.0]] }
}

pub(super) struct LightAttenuationTarget {
    pub(super) size: (u32, u32),
    pub(super) _texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
}

pub(super) struct SceneCopyTargets {
    pub(super) size: (u32, u32),
    pub(super) _color_texture: wgpu::Texture,
    pub(super) color_view: wgpu::TextureView,
    pub(super) _depth_texture: wgpu::Texture,
    pub(super) depth_view: wgpu::TextureView,
}

pub(super) fn scene_copy_uniform_bytes(near_plane: f32, size: (u32, u32)) -> [u8; SCENE_COPY_UNIFORM_BYTES as usize] {
    let near = if near_plane.is_finite() && near_plane > 1e-4 {
        near_plane
    } else {
        crate::camera::NEAR
    };
    let w = (size.0.max(1)) as f32;
    let h = (size.1.max(1)) as f32;
    let mut out = [0u8; SCENE_COPY_UNIFORM_BYTES as usize];
    for (i, v) in [near, w, h, 0.0f32].iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// Tests whether a finite axis-aligned bounding box `[min, max]` intersects a finite sphere
/// `(center, radius)`. Rejects non-finite coordinates, non-positive/non-finite radii, and
/// inverted AABB extents (`min[i] > max[i]`) safely (`UNVERIFIED` host culling utility).
pub fn aabb_intersects_sphere(min: [f32; 3], max: [f32; 3], center: [f32; 3], radius: f32) -> bool {
    if !radius.is_finite()
        || radius <= 0.0
        || !min.iter().all(|v| v.is_finite())
        || !max.iter().all(|v| v.is_finite())
        || !center.iter().all(|v| v.is_finite())
        || min[0] > max[0]
        || min[1] > max[1]
        || min[2] > max[2]
    {
        return false;
    }
    let mut dist_sq = 0.0f64;
    for i in 0..3 {
        let c = f64::from(center[i]);
        let lo = f64::from(min[i]);
        let hi = f64::from(max[i]);
        let d = if c < lo {
            lo - c
        } else if c > hi {
            c - hi
        } else {
            0.0
        };
        dist_sq += d * d;
    }
    let r = f64::from(radius);
    let r_sq = r * r;
    dist_sq.is_finite() && r_sq.is_finite() && dist_sq <= r_sq
}

/// Resize-invariant fullscreen pass bind groups cached across steady-state frames in
/// [`SceneRenderer::encode_with_backdrop_and_viewmodel_depth`], rebuilt only when
/// [`PostProcessPass::targets_generation`] changes on initial allocation or viewport resize.
pub(super) struct CachedEncodeBindGroups {
    pub(super) targets_gen: u64,
    pub(super) light_attenuation_bg: wgpu::BindGroup,
    pub(super) edge_apply_world_bg: wgpu::BindGroup,
    pub(super) height_fog_bg: wgpu::BindGroup,
    pub(super) scene_copy_bg: wgpu::BindGroup,
}

/// Cached foreground viewmodel `EdgeApply` bind group keyed by the active `vm_depth` view.
pub(super) struct CachedVmEdgeBindGroup {
    pub(super) vm_depth_view: wgpu::TextureView,
    pub(super) bind_group: wgpu::BindGroup,
}

/// The uploaded scene and the pipelines that draw it.
pub struct SceneRenderer {
    pub(super) format: wgpu::TextureFormat,
    pub(super) shared_resources: Arc<SharedDeviceResources>,
    pub(super) pipelines: DetMap<(Pass, bool, bool), wgpu::RenderPipeline>,
    pub(super) depth_prepass_pipelines: DetMap<(bool, bool), wgpu::RenderPipeline>,
    pub(super) globals: wgpu::Buffer,
    pub(super) lights_buffer: wgpu::Buffer,
    pub(super) shadow_globals: wgpu::Buffer,
    pub(super) shadow_globals_group: wgpu::BindGroup,
    pub(super) _shadow_depth_texture: wgpu::Texture,
    pub(super) shadow_depth_view: wgpu::TextureView,
    pub(super) shadow_map_dim: u32,
    pub(super) shadow_strength: f32,
    pub(super) debug_pass_mode: DebugPassMode,
    pub(super) decals_enabled: bool,
    pub(super) terrain_shadow_bound: bool,
    pub(super) terrain_sm3_bound: bool,
    pub(super) has_borealis_mesh: bool,
    pub(super) edge_apply_world_uniform: wgpu::Buffer,
    pub(super) edge_apply_fg_uniform: wgpu::Buffer,
    pub(super) height_fog_uniform: wgpu::Buffer,
    pub(super) light_attenuation_uniform: wgpu::Buffer,
    pub(super) light_attenuation_target: Option<LightAttenuationTarget>,
    pub(super) scene_copy_uniform: wgpu::Buffer,
    pub(super) scene_copy_targets: Option<SceneCopyTargets>,
    pub(super) cached_encode_bgs: Option<CachedEncodeBindGroups>,
    pub(super) cached_vm_edge_bg: Option<CachedVmEdgeBindGroup>,
    pub(super) encode_bind_group_rebuilds: usize,
    pub(super) live_overrides: LiveRenderOverrides,
    pub(super) aurora_sky_override: Option<AuroraSkyParams>,
    pub(super) last_aurora_palette_words: Option<[u32; 2]>,
    pub(super) dynamic_light_count: AtomicUsize,
    pub(super) light_cache: Mutex<DynamicLightCache>,
    pub(super) dynamic_light_cull_distance_uu: f32,
    pub(super) detail_cull_min_dist_uu: f32,
    pub(super) detail_cull_tan_threshold: f32,
    pub(super) shadow_opaque_scratch: Vec<usize>,
    pub(super) shadow_masked_scratch: Vec<usize>,
    pub(super) sky_visible_scratch: Vec<usize>,
    pub(super) opaque_visible_scratch: Vec<usize>,
    pub(super) masked_visible_scratch: Vec<usize>,
    pub(super) blended_scratch: Vec<(usize, u32, [f32; 3])>,
    pub(super) blended_sort_scratch: Vec<(f64, usize, u32)>,
    pub(super) sm3_light_spheres_scratch: Vec<([f32; 3], f32)>,
    /// Precomputed pass-partitioned, state-sorted draw-order index lists built ONCE at upload time
    /// so every pass minimizes GPU pipeline/bind-group/mesh switches with zero per-frame sorting
    /// (`UNVERIFIED` host hot-path optimization).
    pub(super) sky_batches: Vec<usize>,
    pub(super) opaque_batches: Vec<usize>,
    pub(super) masked_batches: Vec<usize>,
    pub(super) blended_batches: Vec<usize>,
    pub(super) shadow_opaque_batches: Vec<usize>,
    pub(super) shadow_masked_batches: Vec<usize>,
    pub(super) depth_prepass_batches: Vec<usize>,
    pub(super) sm3_sun_batches: Vec<usize>,
    pub(super) sm3_dl_batches: Vec<usize>,
    /// Generation-stamped per-batch visibility table (`batch_visible_mark[idx] == visible_frame_gen`
    /// means `batches[idx]` passed Pass 2 frustum/detail culling this frame; zero per-frame clearing).
    pub(super) batch_visible_mark: Vec<u32>,
    pub(super) visible_frame_gen: u32,
    /// Cached 4-variant additive SM3 dynamic-light pipelines (avoids per-frame mutex locks & clones).
    pub(super) sm3_dyn_light_pipelines_cache: Option<[wgpu::RenderPipeline; 4]>,
    /// Last bit-exact `Sm3FrameUniforms` uploaded to static `sm3_runtime` and attached `terrain`,
    /// plus last-written per-frame uniform buffer bytes to skip redundant `queue.write_buffer` calls
    /// on steady-state frames (`UNVERIFIED` host hot-path optimization).
    pub(super) last_uploaded_sm3_frame: Option<Sm3FrameUniforms>,
    pub(super) last_uploaded_terrain_sm3_frame: Option<Sm3FrameUniforms>,
    pub(super) last_globals_bytes: Option<[u8; GLOBALS_BYTES as usize]>,
    pub(super) last_shadow_globals_bytes: Option<[u8; 64]>,
    pub(super) last_height_fog_bytes: Option<[u8; HEIGHT_FOG_UNIFORM_BYTES as usize]>,
    pub(super) last_light_atten_bytes: Option<[u8; LIGHT_ATTENUATION_UNIFORM_BYTES as usize]>,
    pub(super) last_edge_world_bytes: Option<[u8; EDGE_APPLY_UNIFORM_BYTES as usize]>,
    pub(super) last_scene_copy_bytes: Option<[u8; SCENE_COPY_UNIFORM_BYTES as usize]>,
    pub(super) last_terrain_shadow_bytes: Option<[u8; 80]>,
    pub(super) last_terrain_uniform_key: Option<(Mat4, [f32; 3], TerrainLightingUniform, f32)>,
    pub(super) globals_group: wgpu::BindGroup,
    pub(super) lighting: Lighting,
    pub(super) sky_time_of_day: Option<f32>,
    pub(super) material_groups: Vec<wgpu::BindGroup>,
    pub(super) default_group: wgpu::BindGroup,
    /// Deduplicated lighting bind groups referenced via `GpuBatch::resolved_lighting`.
    pub(super) lighting_groups: Vec<wgpu::BindGroup>,
    pub(super) default_lighting: wgpu::BindGroup,
    /// Merged GPU arena buffers holding per-vertex light map / `OverrideVertexColors` streams.
    pub(super) vertex_light_arenas: Vec<wgpu::Buffer>,
    /// By lighting slot: sub-slice inside `vertex_light_arenas`.
    pub(super) vertex_lights: Vec<Option<ArenaSlice>>,
    pub(super) zero_light: wgpu::Buffer,
    /// Merged GPU arena buffers holding static mesh vertices and indices.
    pub(super) vertex_arenas: Vec<wgpu::Buffer>,
    pub(super) index_arenas: Vec<wgpu::Buffer>,
    pub(super) meshes: Vec<GpuMesh>,
    pub(super) instances: Option<wgpu::Buffer>,
    pub(super) dynamic_instances: DetMap<ExportKey, Vec<DynamicInstanceSlot>>,
    pub(super) actor_visibility_keys: DetMap<String, Vec<ExportKey>>,
    pub(super) dirty_visibility_keys: Vec<ExportKey>,
    pub(super) visibility_write_scratch: Vec<u8>,
    pub(super) batches: Vec<GpuBatch>,
    pub(super) terrain: Option<TerrainRenderer>,
    pub(super) bsp: Option<BspRenderer>,
    pub(super) postprocess: PostProcessPass,
    pub(super) pending_vm_depth: Option<wgpu::TextureView>,
    pub(super) last_depth_prepass_draws: usize,
    pub(super) last_visible_draws: usize,
    pub(super) last_culled_draws: usize,
    pub(super) last_visible_blended: usize,
    pub(super) last_culled_blended: usize,
    pub(super) last_state_binds: StateBindStats,
    pub(super) sm3_library: Option<Arc<Sm3ShaderLibrary>>,
    pub(super) sm3_runtime: Option<Sm3RuntimeScene>,
    pub(super) sm3_shaders_enabled: bool,
    pub(super) last_sm3_frame_uniforms: Option<Sm3FrameUniforms>,
    pub upload: UploadStats,
}

/// Resolves one BSP batch's diffuse texture, optional normal map, and linear tint through `textures` using
/// pre-resolved [`BspMaterialPaths`] (lane V4 wiring; UNVERIFIED).
pub fn resolve_bsp_material_input(
    paths: Option<&BspMaterialPaths>,
    textures: &mut dyn FnMut(&str) -> Result<TextureAsset, String>,
) -> BspMaterialInput {
    let Some(paths) = paths else {
        return BspMaterialInput::fallback_neutral();
    };
    let mut pick_decoded = |candidates: &[crate::draw::DiffuseCandidate]| -> Option<TextureAsset> {
        let mut failed: Vec<String> = Vec::new();
        loop {
            let pick = pick_from(candidates, &|p| !failed.iter().any(|f| f == p))?;
            let path = pick.path.clone();
            match textures(&path) {
                Ok(tex) => return Some(tex),
                Err(_) => failed.push(path),
            }
        }
    };
    let diffuse = pick_decoded(&paths.diffuse);
    let normal_map = pick_decoded(&paths.normal);
    let tint = sanitize_rgb(paths.tint, [1.0, 1.0, 1.0]);
    BspMaterialInput::new(diffuse, normal_map, tint)
}

