//! What each of larp's options does, for the tip on its row. Only an option whose label leaves a
//! question open has a sentence; the facts are those of larp's own menu.

/// What the option of larp's key `key` does; empty for one whose label says it.
pub(crate) fn option(key: &str) -> &'static str {
    match key {
        // Display.
        "resolution" => "Size of the finished picture.",
        "sync_interval" => "Screen refreshes each frame stays up.",
        "background_fps" => "Fewer frames when inactive.",
        "stretch" => "Fills the window, whatever shape the picture has.",
        "tearing" => "A shorter delay, but the picture can tear.",
        "exposure" => "How bright the whole picture is.",
        "hdr" => "Needs a screen in HDR mode.",
        "hdr_paper_white" => "Brightness of menus and HUD.",
        "hdr_peak_nits" => "The brightest your screen can show.",
        "vignette" => "Dark corners and edges of the picture.",
        "screen_gradient" => "Tinted edges over the picture.",
        "film_grain" => "Noise over the picture.",
        "lens_flares" => "Flares that the sun and bright lights leave.",
        "color_filter" => "How much of the game's warm tint stays.",
        "heat_haze" => "Shimmering air over hot ground.",
        "depth_of_field" => "Blurs what the camera is not focused on.",
        "fov_third_on_foot" | "fov_third_vehicle" | "fov_first_on_foot" | "fov_first_vehicle" => {
            "How wide the view is, in degrees."
        }
        "language" => "The language of larp's own menu and panels.",
        "game_language" => "The language of the game itself.",
        "weather_fix" => "Experimental: unsticks frozen weather.",
        "weather_rain_sky" => "Experimental: clouds in the sky when it rains.",
        "style" => "The look of larp's own menu.",
        "hud_placement" => "Experimental: where the radar stands on an ultrawide screen.",
        "hud_scale" => "Experimental: how large the radar is.",
        // Controls.
        "first_person" => "The view from the character's eyes. F7 switches it too.",
        "first_person_on_foot" | "first_person_vehicle" => "Lets F7 switch to it.",
        "native_kbm" => "The game's own handling instead of larp's.",
        "prompts" => "Which buttons the game's hints show.",
        // HUD and stats.
        "perf_overlay" => "Frames and times over the game. F9 switches it too.",
        // Memory.
        "nvapi_cvv" => "NVIDIA cards with Resizable BAR only.",
        // Upscaling.
        "upscaler" => "Draws a smaller picture and enlarges it: more frames.",
        "upscaler_mode" => "How small the picture is before it is enlarged.",
        "upscaler_stabilise" => "Calms flicker in reflections and shadows.",
        "dlss_preset" => "The model DLSS uses.",
        "upscaler_sharpening" => "Sharpens the enlarged picture.",
        "ray_reconstruction" => "Cleaner ray-traced light. RTX cards with DLSS only.",
        "scaling_mode" => "The game's own render size, unused while an upscaler runs.",
        "texture_detail" => "Coarser textures take less video memory.",
        "draw_scale" => "How far away objects and grass stay visible.",
        "shadow_sharpness" => "Sharper sun shadows close to you.",
        "lamp_contact_shadows" => "Small shadows where things touch.",
        "taa" => "Smooths edges. Leave it at its default with an upscaler.",
        // Frames.
        "frame_generation" => "Adds pictures between frames. Needs an upscaler.",
        "frame_generator" => "Which method adds the extra frames.",
        "reflex" => "Shorter delay from button to picture. NVIDIA cards only.",
        "antilag2" => "Shorter delay from button to picture. AMD cards only.",
        "motion_blur_limit" => "How long the blur may get.",
        "motion_blur_scale" => "How strong the blur is.",
        // Quality.
        "global_illumination_quality" => "Light that bounces off surfaces.",
        "subsurface_scatter_quality" => "Light passing through skin.",
        "tessellation" => "Finer shapes on surfaces.",
        "alpha_transmission" => "Light through leaves and cloth.",
        "bvh_quality" => "Detail of what ray tracing sees.",
        "damage_models_enabled" => "Visible damage on vehicles and objects.",
        "decal_quality" => "Marks on surfaces, such as dirt and signs.",
        "deepsurface_quality" => "Tracks left in snow, mud and sand.",
        "lens_flares_screen_res_div_exponent" => "Each step halves the flares' resolution.",
        "pom_quality" => "Fake depth on flat surfaces.",
        "ssro_sample_count" => "Finer reflections and soft shadows on screen.",
        "imposter_quality" => "Flat stand-ins for distant objects.",
        "vrs_enabled" => "Draws parts of the picture coarser to save work.",
        "transfer_queues_enabled" => "Lets the card do several jobs at once.",
        // Shadows.
        "local_shadow_quality" => "Shadows from lamps and headlights.",
        "lamp_shadow_reach" => "How far away lamps keep their sharp shadows.",
        "directional_screen_space_shadow_quality" => "Fine sun shadows of small things.",
        "rt_lod_light_shadows" => "Ray-traced shadows of distant lights.",
        "rt_dynamic_shadows" => "Ray-traced shadows of things that move.",
        "shadow_alpha_shadow_quality" => "Shadows of glass and other see-through things.",
        "shadow_alpha_tinted_shadows" => "Coloured shadows of see-through things.",
        "world_height_shadow_quality" => "Shadows of the landscape.",
        // Textures.
        "decoration_texture_shift" => "Each step halves the resolution of decorations.",
        "grass_lod" | "object_detail_distance" => "How far away full detail is drawn.",
        "texture_distance_all"
        | "texture_distance_high_mat"
        | "texture_distance_medium_mat"
        | "texture_distance_low_mat"
        | "texture_distance_buildings"
        | "texture_distance_objects"
        | "texture_distance_hd_models"
        | "texture_distance_lone_hd"
        | "texture_distance_distant"
        | "texture_distance_far_1"
        | "texture_distance_far_2"
        | "texture_distance_far_3"
        | "texture_distance_far_4" => "How far away textures stay sharp.",
        "small_cull_threshold" => "Smaller things than this are not drawn.",
        "texture_upgrades_a_frame" => "How many textures can sharpen in one frame.",
        "texture_level_bias" => "Below 0 sharper, above 0 blurrier.",
        // Water and volumetrics.
        "volumetrics_quality" => "Fog and shafts of light.",
        "volumetrics_lighting_quality" => "Light in fog.",
        "volumetrics_raymarch_resolution_unclamped" => "Fog at full resolution.",
        "water_reflection_ssr" => "Mirrors only what you see.",
        _ => "",
    }
}
