//! The process that asks the graphics drivers, and the one line it answers with.
//!
//! What larp asks of Direct3D 12 is judged the way vkd3d-proton 3.2 derives it from Vulkan.

use std::io;

use serde::{Deserialize, Serialize};
use vulkano::device::physical::{
    DriverId as VulkanDriver, PhysicalDevice, PhysicalDeviceType, ShaderFloatControlsIndependence,
    SubgroupFeatures,
};
use vulkano::device::{DeviceFeatures, DeviceProperties, QueueFlags};
use vulkano::format::{Format, FormatFeatures};
use vulkano::instance::{Instance, InstanceCreateInfo};
use vulkano::library::LoadingError;
use vulkano::memory::{DeviceAlignment, MemoryHeapFlags};
use vulkano::shader::ShaderStages;
use vulkano::{Validated, Version, VulkanError, VulkanLibrary};

use super::cards::{Card, CardsError, Driver, DriverId, Feature, Kind, Maker};
use super::system;

/// Starts the line with the answer: drivers print lines of their own.
const MARK: &str = "sixstar-cards ";

/// vkd3d-proton's smallest number of descriptors in one array.
const DESCRIPTORS: u32 = 1_000_000;

/// What Direct3D wants to read from a texture without being told its format.
const READABLE: [Format; 18] = [
    Format::R32_SFLOAT,
    Format::R32_UINT,
    Format::R32_SINT,
    Format::R32G32B32A32_SFLOAT,
    Format::R32G32B32A32_UINT,
    Format::R32G32B32A32_SINT,
    Format::R16G16B16A16_SFLOAT,
    Format::R16G16B16A16_UINT,
    Format::R16G16B16A16_SINT,
    Format::R8G8B8A8_UNORM,
    Format::R8G8B8A8_UINT,
    Format::R8G8B8A8_SINT,
    Format::R16_SFLOAT,
    Format::R16_UINT,
    Format::R16_SINT,
    Format::R8_UNORM,
    Format::R8_UINT,
    Format::R8_SINT,
];

/// The corners of triangles that rays can hit.
const CORNERS: [Format; 6] = [
    Format::R32G32_SFLOAT,
    Format::R32G32B32_SFLOAT,
    Format::R16G16_SFLOAT,
    Format::R16G16_SNORM,
    Format::R16G16B16A16_SFLOAT,
    Format::R16G16B16A16_SNORM,
];

/// The ones that tier 1.1 adds.
const MORE_CORNERS: [Format; 7] = [
    Format::R16G16B16A16_UNORM,
    Format::R16G16_UNORM,
    Format::A2B10G10R10_UNORM_PACK32,
    Format::R8G8B8A8_UNORM,
    Format::R8G8_UNORM,
    Format::R8G8B8A8_SNORM,
    Format::R8G8_SNORM,
];

#[derive(Serialize, Deserialize)]
enum Answer {
    Cards(Vec<Card>),
    NoLoader,
    Refused(String),
}

/// Asks the graphics drivers in this process and returns what [`super::cards`] reads. A broken
/// driver can end the process or never return, so only the program started for it calls this.
#[must_use]
pub fn answer() -> String {
    system::end_with_parent();
    let answer = match ask() {
        Ok(cards) => Answer::Cards(cards),
        Err(CardsError::NoVulkanLoader) => Answer::NoLoader,
        Err(error) => Answer::Refused(error.to_string()),
    };
    let json = serde_json::to_string(&answer).expect("plain data always has a JSON form");
    format!("\n{MARK}{json}\n")
}

pub(super) fn read(output: &[u8]) -> Result<Vec<Card>, CardsError> {
    let text = String::from_utf8_lossy(output);
    let json = text
        .lines()
        .find_map(|line| line.strip_prefix(MARK))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "there is no answer"))?;
    match serde_json::from_str(json).map_err(io::Error::from)? {
        Answer::Cards(cards) => Ok(cards),
        Answer::NoLoader => Err(CardsError::NoVulkanLoader),
        Answer::Refused(reason) => Err(CardsError::Refused { reason }),
    }
}

fn ask() -> Result<Vec<Card>, CardsError> {
    let refused = |error: VulkanError| CardsError::Refused {
        reason: error.to_string(),
    };
    let library = VulkanLibrary::new().map_err(|error| match error {
        LoadingError::LibraryLoadFailure(_) => CardsError::NoVulkanLoader,
        LoadingError::VulkanError(error) => refused(error),
    })?;
    let instance = match Instance::new(library, InstanceCreateInfo::default()) {
        Ok(instance) => instance,
        // The loader's way to say that no driver is installed.
        Err(Validated::Error(VulkanError::IncompatibleDriver)) => return Ok(Vec::new()),
        Err(error) => {
            return Err(CardsError::Refused {
                reason: error.to_string(),
            });
        }
    };
    let devices = match instance.enumerate_physical_devices() {
        Ok(devices) => devices,
        // The loader's way to say that none of the installed drivers found a card.
        Err(VulkanError::InitializationFailed) => return Ok(Vec::new()),
        Err(error) => return Err(refused(error)),
    };
    Ok(devices.map(|device| card(&device)).collect())
}

fn card(device: &PhysicalDevice) -> Card {
    let properties = device.properties();
    let driver = driver(properties);
    let rays = Rays::of(device);
    Card {
        name: properties.device_name.clone(),
        maker: Maker::of_vendor(properties.vendor_id),
        kind: match properties.device_type {
            PhysicalDeviceType::DiscreteGpu => Kind::Own,
            PhysicalDeviceType::IntegratedGpu => Kind::BuiltIn,
            PhysicalDeviceType::Cpu => Kind::Software,
            _ => Kind::Other,
        },
        video_memory: video_memory(device, driver.id),
        missing: missing(device, driver.id, rays),
        full_ray_tracing: rays == Rays::Full,
        uuid: properties.device_uuid.filter(|uuid| *uuid != [0; 16]),
        driver,
    }
}

fn driver(properties: &DeviceProperties) -> Driver {
    let id = match properties.driver_id {
        Some(VulkanDriver::MesaRADV) => DriverId::Radv,
        Some(VulkanDriver::NvidiaProprietary) => DriverId::Nvidia,
        Some(VulkanDriver::IntelOpenSourceMesa) => DriverId::Anv,
        _ => DriverId::Other,
    };
    let number = driver_number(id, properties.driver_version);
    let [major, minor, patch] = number;
    Driver {
        id,
        name: properties.driver_name.clone().unwrap_or_default(),
        version: properties
            .driver_info
            .clone()
            .filter(|info| !info.is_empty())
            .unwrap_or_else(|| format!("{major}.{minor}.{patch}")),
        number,
    }
}

/// NVIDIA packs its version in a way of its own.
fn driver_number(id: DriverId, packed: u32) -> [u32; 3] {
    if id == DriverId::Nvidia {
        [packed >> 22, (packed >> 14) & 0xff, (packed >> 6) & 0xff]
    } else {
        let version = Version::from(packed);
        [version.major, version.minor, version.patch]
    }
}

fn video_memory(device: &PhysicalDevice, driver: DriverId) -> u64 {
    let own = device
        .memory_properties()
        .memory_heaps
        .iter()
        .filter(|heap| heap.flags.intersects(MemoryHeapFlags::DEVICE_LOCAL))
        .map(|heap| heap.size);
    // Where the processor reaches only a part of the memory, Mesa splits the card's memory in two,
    // and NVIDIA lists that part again beside the whole.
    if driver == DriverId::Nvidia {
        own.max().unwrap_or(0)
    } else {
        own.fold(0, u64::saturating_add)
    }
}

fn missing(device: &PhysicalDevice, driver: DriverId, rays: Rays) -> Vec<Feature> {
    if device.api_version() < Version::V1_3 {
        return vec![Feature::Vulkan13];
    }
    let features = device.supported_features();
    let needs = [
        (Feature::Direct3D12, offers_direct3d_12(device)),
        (Feature::FeatureLevel12, reaches_feature_level_12(device)),
        (Feature::Barycentrics, features.fragment_shader_barycentric),
        (
            Feature::MeshShaders,
            features.mesh_shader && features.task_shader,
        ),
        (
            Feature::ShaderModel66,
            ShaderSupport::of(device, driver).reaches_6_6(),
        ),
        (Feature::RayTracing, rays != Rays::None),
    ];
    needs
        .into_iter()
        .filter_map(|(feature, there)| (!there).then_some(feature))
        .collect()
}

fn offers_direct3d_12(device: &PhysicalDevice) -> bool {
    let features = device.supported_features();
    let properties = device.properties();
    let one_texel = |single: Option<bool>, bytes: Option<DeviceAlignment>| {
        single == Some(true) || bytes.is_some_and(|bytes| bytes.as_devicesize() == 1)
    };
    // Counted only where descriptors cannot lie in a buffer.
    let many =
        |descriptors: Option<u32>| features.descriptor_buffer || descriptors >= Some(DESCRIPTORS);
    device.supported_extensions().khr_push_descriptor
        && has_direct3d_12_features(features)
        && properties.transform_feedback_queries == Some(true)
        && one_texel(
            properties.storage_texel_buffer_offset_single_texel_alignment,
            properties.storage_texel_buffer_offset_alignment_bytes,
        )
        && one_texel(
            properties.uniform_texel_buffer_offset_single_texel_alignment,
            properties.uniform_texel_buffer_offset_alignment_bytes,
        )
        && many(properties.max_per_stage_descriptor_update_after_bind_sampled_images)
        && many(properties.max_per_stage_descriptor_update_after_bind_storage_images)
        && many(properties.max_per_stage_descriptor_update_after_bind_storage_buffers)
}

fn has_direct3d_12_features(features: &DeviceFeatures) -> bool {
    features.sampler_mirror_clamp_to_edge
        && features.shader_draw_parameters
        && features.robust_buffer_access2
        && features.robust_image_access2
        && features.null_descriptor
        && features.maintenance5
        && features.maintenance6
        && features.vertex_attribute_instance_rate_divisor
        && features.vertex_attribute_instance_rate_zero_divisor
}

fn reaches_feature_level_12(device: &PhysicalDevice) -> bool {
    let features = device.supported_features();
    let properties = device.properties();
    let sparse_queue = device
        .queue_family_properties()
        .iter()
        .any(|family| family.queue_flags.intersects(QueueFlags::SPARSE_BINDING));
    let tiled_resources = features.sparse_binding
        && features.sparse_residency_aliased
        && features.sparse_residency_buffer
        && features.sparse_residency_image2_d
        && features.shader_resource_residency
        && features.shader_resource_min_lod
        && properties.residency_standard2_d_block_shape
        && properties.residency_non_resident_strict
        && !properties.residency_aligned_mip_size
        && properties.filter_minmax_single_component_formats == Some(true)
        && sparse_queue;
    tiled_resources
        && features.logic_op
        && features.vertex_pipeline_stores_and_atomics
        && properties.max_per_stage_descriptor_storage_buffers >= 64
        && properties.max_per_stage_descriptor_storage_images >= 64
        && READABLE.into_iter().all(|format| {
            device.format_properties(format).is_ok_and(|known| {
                known
                    .optimal_tiling_features
                    .intersects(FormatFeatures::STORAGE_READ_WITHOUT_FORMAT)
            })
        })
}

/// What decides the newest shader model.
#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one per question to the driver"
)]
struct ShaderSupport {
    nvidia: bool,
    subgroup_size: u32,
    subgroup_operations: SubgroupFeatures,
    subgroup_stages: ShaderStages,
    /// Constants can be laid out as Direct3D does.
    tight_layout: bool,
    small_integers: bool,
    denormals_chosen: bool,
    denormals_both_ways: bool,
    buffer_atomics_64: bool,
    compute_derivatives: bool,
    /// A compute shader can ask for the size of its groups, or there is only one.
    group_size_chosen: bool,
}

impl ShaderSupport {
    fn of(device: &PhysicalDevice, driver: DriverId) -> Self {
        let features = device.supported_features();
        let properties = device.properties();
        let none = ShaderFloatControlsIndependence::None;
        Self {
            nvidia: driver == DriverId::Nvidia,
            subgroup_size: properties.subgroup_size.unwrap_or(0),
            subgroup_operations: properties.subgroup_supported_operations.unwrap_or_default(),
            subgroup_stages: properties.subgroup_supported_stages.unwrap_or_default(),
            tight_layout: features.scalar_block_layout || features.uniform_buffer_standard_layout,
            small_integers: features.shader_int16 && features.shader_int8,
            denormals_chosen: properties
                .denorm_behavior_independence
                .is_some_and(|independence| independence != none),
            denormals_both_ways: properties.shader_denorm_flush_to_zero_float32 == Some(true)
                && properties.shader_denorm_preserve_float32 == Some(true),
            buffer_atomics_64: features.shader_buffer_int64_atomics,
            // The extension demands one of its two ways, and every driver has this one. The crate
            // knows the feature by the name it had as NVIDIA's own extension, which vkd3d-proton
            // does not look at.
            compute_derivatives: device
                .extension_properties()
                .iter()
                .any(|known| known.extension_name == "VK_KHR_compute_shader_derivatives"),
            group_size_chosen: properties.min_subgroup_size == properties.max_subgroup_size
                || properties
                    .required_subgroup_size_stages
                    .is_some_and(|stages| stages.intersects(ShaderStages::COMPUTE)),
        }
    }

    fn reaches_6_6(&self) -> bool {
        let operations = SubgroupFeatures::ARITHMETIC
            | SubgroupFeatures::BASIC
            | SubgroupFeatures::BALLOT
            | SubgroupFeatures::SHUFFLE
            | SubgroupFeatures::QUAD
            | SubgroupFeatures::VOTE;
        self.subgroup_size >= 4
            && self.subgroup_operations.contains(operations)
            && self
                .subgroup_stages
                .contains(ShaderStages::COMPUTE | ShaderStages::FRAGMENT)
            && self.tight_layout
            && self.small_integers
            && self.denormals_chosen
            && self.buffer_atomics_64
            && self.group_size_chosen
            // NVIDIA's driver does both and says so of neither.
            && (self.nvidia || (self.denormals_both_ways && self.compute_derivatives))
    }
}

/// Direct3D's tiers of ray tracing, as far as larp tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rays {
    None,
    /// Tier 1.0.
    Partial,
    /// Tier 1.1 and above.
    Full,
}

impl Rays {
    fn of(device: &PhysicalDevice) -> Self {
        let features = device.supported_features();
        let properties = device.properties();
        let corners = |formats: &[Format]| {
            formats.iter().all(|&format| {
                device.format_properties(format).is_ok_and(|known| {
                    known
                        .buffer_features
                        .intersects(FormatFeatures::ACCELERATION_STRUCTURE_VERTEX_BUFFER)
                })
            })
        };
        let partial = features.ray_tracing_pipeline
            && features.acceleration_structure
            && properties.max_ray_hit_attribute_size >= Some(32)
            && properties.shader_group_handle_size == Some(32)
            && properties
                .shader_group_base_alignment
                .is_some_and(|bytes| bytes <= 64)
            && properties
                .shader_group_handle_alignment
                .is_some_and(|bytes| bytes <= 32)
            && corners(&CORNERS);
        if !partial {
            Self::None
        } else if features.ray_query
            && features.ray_traversal_primitive_culling
            && corners(&MORE_CORNERS)
        {
            Self::Full
        } else {
            Self::Partial
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card that just reaches shader model 6.6.
    fn support() -> ShaderSupport {
        ShaderSupport {
            nvidia: false,
            subgroup_size: 4,
            subgroup_operations: SubgroupFeatures::ARITHMETIC
                | SubgroupFeatures::BASIC
                | SubgroupFeatures::BALLOT
                | SubgroupFeatures::SHUFFLE
                | SubgroupFeatures::QUAD
                | SubgroupFeatures::VOTE,
            subgroup_stages: ShaderStages::COMPUTE | ShaderStages::FRAGMENT,
            tight_layout: true,
            small_integers: true,
            denormals_chosen: true,
            denormals_both_ways: true,
            buffer_atomics_64: true,
            compute_derivatives: true,
            group_size_chosen: true,
        }
    }

    #[test]
    fn shader_model_6_6_needs_every_part() {
        type Take = fn(&mut ShaderSupport);

        assert!(support().reaches_6_6());
        let takes: [(&str, Take); 11] = [
            ("size", |it| it.subgroup_size = 3),
            ("operations", |it| {
                it.subgroup_operations -= SubgroupFeatures::QUAD;
            }),
            ("compute", |it| it.subgroup_stages = ShaderStages::FRAGMENT),
            ("fragment", |it| it.subgroup_stages = ShaderStages::COMPUTE),
            ("layout", |it| it.tight_layout = false),
            ("integers", |it| it.small_integers = false),
            ("denormals", |it| it.denormals_chosen = false),
            ("both denormals", |it| it.denormals_both_ways = false),
            ("atomics", |it| it.buffer_atomics_64 = false),
            ("derivatives", |it| it.compute_derivatives = false),
            ("group size", |it| it.group_size_chosen = false),
        ];
        for (part, take) in takes {
            let mut card = support();
            take(&mut card);
            assert!(!card.reaches_6_6(), "without {part}");
        }
    }

    #[test]
    fn nvidia_is_excused_from_what_its_driver_does_not_report() {
        let silent = ShaderSupport {
            nvidia: true,
            denormals_both_ways: false,
            compute_derivatives: false,
            ..support()
        };
        assert!(silent.reaches_6_6());
        let incapable = ShaderSupport {
            denormals_chosen: false,
            ..silent
        };
        assert!(!incapable.reaches_6_6());
    }

    #[test]
    fn driver_versions_are_unpacked_the_way_each_maker_packs_them() {
        // 620.85.02, with the fields 10, 8, 8 and 6 bits wide.
        assert_eq!(
            driver_number(DriverId::Nvidia, 2_601_861_248),
            [620, 85, 2],
            "NVIDIA"
        );
        // 26.3.1, with the fields 10, 10 and 12 bits wide.
        assert_eq!(
            driver_number(DriverId::Radv, 109_064_193),
            [26, 3, 1],
            "Mesa"
        );
    }
}
