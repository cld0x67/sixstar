//! The approved F10 table from `larp-f10-settings.md` (larp v1.3.1), independent of the code,
//! with larp's v1.4 rows and choices and the shadow switches at the next start.

use sixstar::engine::list::{ALLOWED, Control, DefaultValue, Destination, Fault, Place, Setting};

/// The 159 offered options as `key|name|group|section|choices|control|default|next_start|saved`,
/// in larp's F10 group order, derived from the research table.
const FIXTURE: &str = "\
console|--console|Display|Output|series-x,series-s|picker|=series-x|yes|menu_style
display_mode|LARP_DISPLAY_MODE|Display|Output|windowed,borderless|picker|=windowed|no|menu_style
tearing|tearing|Display|Output|1,0|switch|=1|no|menu_style
resolution|LARP_RESOLUTION|Display|Output|3840x2160,5120x1440,3440x1440,3840x1200,2880x1800,2560x1600,1920x1200,1280x800,2560x1440,1920x1080,1664x936,1280x720|picker|dynamic|yes|picture
frame_rate|LARP_FRAME_RATE|Display|Output|15,20,25,30,35,40,45,50,55,60|slider|dynamic|no|picture
background_fps|background_fps|Display|Output|off,5,10,15,20,30,60|picker|=off|no|picture
sync_interval|sync_interval|Display|Output|1,2,3,4|slider|dynamic|no|picture
stretch|stretch|Display|Output|0,1|switch|=0|yes|menu_style
gamma|gamma|Display|Picture|0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30|slider|dynamic|no|picture
exposure|exposure|Display|Picture|-2.0,-1.95,-1.9,-1.85,-1.8,-1.75,-1.7,-1.65,-1.6,-1.55,-1.5,-1.45,-1.4,-1.35,-1.3,-1.25,-1.2,-1.15,-1.1,-1.05,-1.0,-0.95,-0.9,-0.85,-0.8,-0.75,-0.7,-0.65,-0.6,-0.55,-0.5,-0.45,-0.4,-0.35,-0.3,-0.25,-0.2,-0.15,-0.1,-0.05,0.0,+0.05,+0.1,+0.15,+0.2,+0.25,+0.3,+0.35,+0.4,+0.45,+0.5,+0.55,+0.6,+0.65,+0.7,+0.75,+0.8,+0.85,+0.9,+0.95,+1.0,+1.05,+1.1,+1.15,+1.2,+1.25,+1.3,+1.35,+1.4,+1.45,+1.5,+1.55,+1.6,+1.65,+1.7,+1.75,+1.8,+1.85,+1.9,+1.95,+2.0|slider|=0.0|no|picture
hdr|LARP_HDR|Display|HDR|off,on|switch|=off|yes|picture
hdr_paper_white|LARP_HDR_PAPER_WHITE|Display|HDR|80,90,100,110,120,130,140,150,160,170,180,190,200,203,210,220,230,240,250,260,270,280,290,300,310,320,330,340,350,360,370,380,390,400,410,420,430,440,450,460,470,480,490,500|slider|=150|no|picture
hdr_peak_nits|LARP_HDR_MAX_NITS|Display|HDR|400,500,600,700,800,900,1000,1100,1200,1300,1400,1500,1600,1700,1800,1900,2000,2500,3000,4000,5000,10000|slider|dynamic|yes|picture
vignette|vignette|Display|Screen effects|off,on|switch|=on|no|picture
screen_gradient|screen_gradient|Display|Screen effects|off,on|switch|=on|no|picture
film_grain|film_grain|Display|Screen effects|off,on|switch|=on|no|picture
lens_flares|lens_flares|Display|Screen effects|off,on|switch|=on|no|picture
color_filter|color_filter|Display|Screen effects|off,10%,20%,30%,40%,50%,60%,70%,80%,90%,100%|picker|=100%|no|picture
heat_haze|heat_haze|Display|Screen effects|1,0|switch|=1|yes|menu_style
depth_of_field|depth_of_field|Display|Screen effects|1,0|switch|=1|yes|menu_style
fov_third_on_foot|fov_third_on_foot|Display|Field of view|80,81,82,83,84,85,86,87,88,89,90,91,92,93,94,95,96,97,98,99,100,101,102,103,104,105,106,107,108,109,110,111,112,113,114,115,116,117,118,119,120|slider|dynamic|no|picture
fov_third_vehicle|fov_third_vehicle|Display|Field of view|80,81,82,83,84,85,86,87,88,89,90,91,92,93,94,95,96,97,98,99,100,101,102,103,104,105,106,107,108,109,110,111,112,113,114,115,116,117,118,119,120|slider|dynamic|no|picture
fov_first_on_foot|fov_first_on_foot|Display|Field of view|80,81,82,83,84,85,86,87,88,89,90,91,92,93,94,95,96,97,98,99,100,101,102,103,104,105,106,107,108,109,110,111,112,113,114,115,116,117,118,119,120|slider|dynamic|no|picture
fov_first_vehicle|fov_first_vehicle|Display|Field of view|80,81,82,83,84,85,86,87,88,89,90,91,92,93,94,95,96,97,98,99,100,101,102,103,104,105,106,107,108,109,110,111,112,113,114,115,116,117,118,119,120|slider|dynamic|no|picture
language|language|Display|Language|en,de,fr,pl,tr,zh-CN,zh-TW,es,pt-BR,ru,it|picker|own:auto|no|picture
game_language|game_language|Display|Language|auto,en-US,de-DE,fr-FR,it-IT,es-ES,es-MX,pt-BR,pl-PL,ru-RU,ko-KR,zh-CN,zh-TW|picker|=auto|yes|menu_style
weather_fix|weather_fix|Display|Weather|off,on|switch|=off|yes|picture
weather_rain_sky|weather_rain_sky|Display|Weather|off,on|switch|=off|yes|picture
style|style|Display|Menu|classic,new|picker|=classic|no|menu_style
see|see|Display|Menu|0,10,20,30,40,50,60,70,80|slider|=20|no|menu_style
text|text|Display|Menu|small,medium,large,xlarge|picker|=small|no|menu_style
hud_placement|hud_placement|Display|Other|centered,screen edges|picker|=centered|no|picture
hud_scale|hud_scale|Display|Other|50%,55%,60%,65%,70%,75%,80%,85%,90%,95%,100%,105%,110%,115%,120%,125%,130%,135%,140%,145%,150%|slider|=100%|no|picture
sensitivity|sensitivity|Controls|Mouse|0.25,0.5,0.75,1,1.25,1.5,2,3|slider|=1|no|controls
invert_y|invert_y|Controls|Mouse|0,1|switch|=0|no|controls
wheel_invert|wheel_invert|Controls|Mouse|0,1|switch|=0|no|controls
native_kbm|native_kbm|Controls|Mouse|0,1|switch|=0|yes|menu_style
first_person|first_person|Controls|Camera|off,on|switch|=off|no|picture
first_person_on_foot|first_person_on_foot|Controls|Camera|off,on|switch|=on|no|picture
first_person_vehicle|first_person_vehicle|Controls|Camera|off,on|switch|=on|no|picture
vehicle_auto_center|vehicle_auto_center|Controls|Camera|on,auto,off|picker|=on|no|controls
keyboard_driving|keyboard_driving|Controls|Vehicle|on,off|switch|dynamic|no|controls
controls|controls|Controls|Controller|auto,direct,mnk,pad|picker|=auto|yes|menu_style
prompts|prompts|Controls|Controller|auto,xbox,playstation,nintendo,keys|picker|=auto|yes|menu_style
ds_triggers|ds_triggers|Controls|Controller|auto,1,0|picker|=auto|yes|menu_style
ds_trigger_strength|ds_trigger_strength|Controls|Controller|strong,medium,weak,off|picker|=strong|no|menu_style
ds_lightbar|ds_lightbar|Controls|Controller|dynamic,off,blue,red,amber,magenta,white|picker|=dynamic|no|menu_style
ds_haptics|ds_haptics|Controls|Controller|auto,1,0|picker|=auto|no|menu_style
haptics_gain|haptics_gain|Controls|Controller|0,1,2,3,4,5,6,7,8,9,10,11,12,13,14|slider|=8|no|menu_style
profile|profile|Controls||classic,modern,custom|picker|=classic|no|controls
enabled|enabled|Controls||on,off|switch|=on|no|controls
advisor|advisor|HUD and stats|On-screen indicators|1,0|switch|=1|yes|menu_style
perf_overlay|perf_overlay|HUD and stats|Performance panels|0,mini,1,full|picker|=0|yes|menu_style
panel_corner|panel_corner|HUD and stats|Performance panels|top-left,top-right,bottom-left,bottom-right|picker|=top-left|no|menu_style
panel_scale|panel_scale|HUD and stats|Performance panels|50,55,60,65,70,75,80,85,90,95,100,105,110,115,120,125,130,135,140,145,150|slider|=100|no|menu_style
panel_opacity|panel_opacity|HUD and stats|Performance panels|0,5,10,15,20,25,30,35,40,45,50,55,60,65,70,75,80,85,90,95,100|slider|=50|no|menu_style
panel_color|panel_color|HUD and stats|Performance panels|black,plum,graphite,navy,petrol,forest,wine,violet,brown,midnight|picker|=black|no|menu_style
panel_small_detail|panel_small_detail|HUD and stats|Small panel|1,0|switch|=1|no|menu_style
stream_budget|--stream-budget|Memory|Memory budgets|default,1500,1750,2000,2250,2500,2750,3000,3250,3500,3750,4000,4250,4500,4750,5000,5250,5500,5750,6000,6250,6500,6750,7000,7250,7500,7750,8000|picker|=default|yes|menu_style
card_budget|--card-budget|Memory|Memory budgets|default,4096,6144,8192,10240,12288|picker|=default|yes|menu_style
nvapi_cvv|nvapi_cvv|Memory|Memory budgets|off,on|switch|=off|yes|picture
upscaler|LARP_UPSCALER|Upscaling|Upscaler|off,dlss,fsr,xess|picker|dynamic|no|picture
upscaler_mode|LARP_UPSCALER_SCALE|Upscaling|Upscaler|native,ultra quality,quality,balanced,performance,ultra performance|picker|=performance|no|picture
scaling_mode|scaling_mode|Upscaling|Upscaler|1/1,1/2,2/3,3/4,4/5,5/6,7/8,9/10,11/12,14/15,29/30|picker|dynamic|no|picture
upscaler_stabilise|upscaler_stabilise|Upscaling|Upscaler|off,notch,temporal,on,strong|picker|=on|no|picture
dlss_preset|dlss_preset|Upscaling|Upscaler|auto,J,K,L,M|picker|=auto|yes|menu_style
upscaler_sharpening|LARP_SHARPENING|Upscaling|Upscaler|off,0.05,0.1,0.15,0.2,0.25,0.3,0.35,0.4,0.45,0.5,0.55,0.6,0.65,0.7,0.75,0.8,0.85,0.9,0.95,1|picker|=0.2|no|picture
ray_reconstruction|ray_reconstruction|Upscaling|Upscaler|off,on|switch|=off|no|picture
taa|taa|Upscaling|Detail|0,1,2|slider|dynamic|no|picture
texture_detail|LARP_TEXTURE_DETAIL|Upscaling|Detail|full,1 level down,2 levels down|picker|=full|no|picture
draw_scale|draw_scale|Upscaling|Detail|20%,25%,30%,35%,40%,45%,50%,55%,60%,65%,70%,75%,80%,85%,90%,95%,100%,105%,110%,115%,120%,125%,130%,135%,140%,145%,150%|slider|=100%|no|picture
shadow_sharpness|shadow_sharpness|Upscaling|Detail|off,5%,10%,15%,20%,25%,30%,35%,40%,45%,50%,55%,60%,65%,70%,75%,80%,85%,90%,95%,100%|picker|=off|no|picture
lamp_contact_shadows|lamp_contact_shadows|Upscaling|Detail|1,auto,0|picker|=1|yes|menu_style
frame_generation|LARP_FRAME_GENERATION|Frames|Frame generation|off,2x,3x,4x,5x,6x|picker|=off|no|picture
frame_generator|LARP_FRAME_GENERATOR|Frames|Frame generation|dlss,fsr,mvfg,xess|picker|dynamic|no|picture
fg_backend|fg_backend|Frames|Frame generation|auto,ngx,streamline|picker|=auto|yes|menu_style
mfg_unlocker|mfg_unlocker|Frames|Compatibility mods|auto,1,0|picker|=auto|yes|menu_style
reflex|LARP_REFLEX|Frames|Latency|off,on,boost|picker|=on|no|picture
antilag2|antilag2|Frames|Latency|off,on|switch|=off|no|picture
motion_blur|motion_blur|Frames|Motion blur|off,on|switch|dynamic|no|picture
motion_blur_limit|motion_blur_limit|Frames|Motion blur|4,6,8,10,12,14,16,18,20,22,24,26,28,30,32|slider|dynamic|no|picture
motion_blur_scale|motion_blur_scale|Frames|Motion blur|0.05,0.1,0.15,0.2,0.25,0.3,0.35,0.4,0.45,0.5,0.55,0.6,0.65,0.7,0.75,0.8,0.85,0.9,0.95,1,1.05,1.1,1.15,1.2,1.25,1.3,1.35,1.4,1.45,1.5,1.55,1.6,1.65,1.7,1.75,1.8,1.85,1.9,1.95,2|slider|dynamic|no|picture
global_illumination_quality|global_illumination_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
lighting_quality|lighting_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
mirror_quality|mirror_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
particle_quality|particle_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
reflection_quality|reflection_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
subsurface_scatter_quality|subsurface_scatter_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
tessellation|tessellation|Quality||low,medium,high,ultra|picker|dynamic|no|untested
alpha_transmission|alpha_transmission|Quality||low,medium,high,ultra|picker|dynamic|no|untested
bvh_quality|bvh_quality|Quality||low,medium,high,ultra|picker|dynamic|yes|untested
damage_models_enabled|damage_models_enabled|Quality||off,on|switch|dynamic|no|untested
decal_quality|decal_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
deepsurface_quality|deepsurface_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
fur_display_quality|fur_display_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
hair_gpu_memory_budget|hair_gpu_memory_budget|Quality||low,medium,high,ultra|picker|dynamic|no|untested
hair_simulation_quality|hair_simulation_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
lens_flares_screen_res_div_exponent|lens_flares_screen_res_div_exponent|Quality||0,1,2,3,4|slider|dynamic|no|untested
pom_quality|pom_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
ssro_sample_count|ssro_sample_count|Quality||1,2,4,8|slider|dynamic|no|untested
transfer_queues_enabled|transfer_queues_enabled|Quality||off,on|switch|dynamic|no|untested
tree_quality|tree_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
tree_tessellation_enabled|tree_tessellation_enabled|Quality||off,on|switch|dynamic|no|untested
imposter_quality|imposter_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
vehicle_hd_count|vehicle_hd_count|Quality||0,1,2,3,4,5,6,7,8|slider|dynamic|no|untested
map_msaa|map_msaa|Quality||off,on|switch|dynamic|no|untested
vrs_enabled|vrs_enabled|Quality||off,on|switch|dynamic|no|untested
timecycle_quality|timecycle_quality|Quality||low,medium,high,ultra|picker|dynamic|no|untested
directional_shadow_quality|directional_shadow_quality|Shadows||low,medium,high,ultra|picker|dynamic|no|untested
local_shadow_quality|local_shadow_quality|Shadows||low,medium,high,ultra|picker|dynamic|no|untested
lamp_shadow_reach|lamp_shadow_reach|Shadows||1,1.5,2,2.5|slider|=1|yes|menu_style
directional_screen_space_shadow_quality|directional_screen_space_shadow_quality|Shadows||0,1,2,3|slider|dynamic|no|untested
rt_directional_shadows|rt_directional_shadows|Shadows||low,medium,high,ultra|picker|dynamic|no|untested
rt_local_shadows|rt_local_shadows|Shadows||low,medium,high,ultra|picker|dynamic|yes|untested
rt_lod_light_shadows|rt_lod_light_shadows|Shadows||off,on|switch|dynamic|no|untested
rt_dynamic_shadows|rt_dynamic_shadows|Shadows||off,on|switch|dynamic|no|untested
shadow_alpha_shadow_quality|shadow_alpha_shadow_quality|Shadows||low,medium,high,ultra|picker|dynamic|no|untested
shadow_alpha_tinted_shadows|shadow_alpha_tinted_shadows|Shadows||off,on|switch|dynamic|yes|untested
shadow_grass_shadows|shadow_grass_shadows|Shadows||low,medium,high,ultra|picker|dynamic|no|untested
shadow_long_shadows|shadow_long_shadows|Shadows||off,on|switch|dynamic|yes|untested
shadow_particle_shadows|shadow_particle_shadows|Shadows||off,on|switch|dynamic|yes|untested
shadow_soft_shadows|shadow_soft_shadows|Shadows||low,medium,high,ultra|picker|dynamic|no|untested
world_height_shadow_quality|world_height_shadow_quality|Shadows||0,1,2,3|slider|dynamic|no|untested
decoration_texture_shift|decoration_texture_shift|Textures||0,1,2,3|slider|dynamic|no|untested
grass_lod|grass_lod|Textures||0.25,0.3,0.35,0.4,0.45,0.5,0.55,0.6,0.65,0.7,0.75,0.8,0.85,0.9,0.95,1,1.05,1.1,1.15,1.2,1.25,1.3,1.35,1.4,1.45,1.5,1.55,1.6,1.65,1.7,1.75,1.8,1.85,1.9,1.95,2,2.25,2.5,2.75,3,3.25,3.5,3.75,4|slider|dynamic|no|untested
object_detail_distance|object_detail_distance|Textures||0.25,0.3,0.35,0.4,0.45,0.5,0.55,0.6,0.65,0.7,0.75,0.8,0.85,0.9,0.95,1,1.05,1.1,1.15,1.2,1.25,1.3,1.35,1.4,1.45,1.5,1.55,1.6,1.65,1.7,1.75,1.8,1.85,1.9,1.95,2,2.25,2.5,2.75,3,3.25,3.5,3.75,4|slider|dynamic|no|untested
texture_distance_all|texture_distance_all|Textures||0.25,0.3,0.35,0.4,0.45,0.5,0.55,0.6,0.65,0.7,0.75,0.8,0.85,0.9,0.95,1,1.05,1.1,1.15,1.2,1.25,1.3,1.35,1.4,1.45,1.5,1.55,1.6,1.65,1.7,1.75,1.8,1.85,1.9,1.95,2,2.25,2.5,2.75,3,3.25,3.5,3.75,4|slider|dynamic|no|untested
texture_distance_high_mat|texture_distance_high_mat|Textures||0.0625,0.125,0.1875,0.25,0.375,0.5,1|slider|dynamic|no|untested
texture_distance_medium_mat|texture_distance_medium_mat|Textures||0.125,0.25,0.375,0.5,0.75,1,2|slider|dynamic|no|untested
texture_distance_low_mat|texture_distance_low_mat|Textures||0.25,0.3,0.35,0.4,0.45,0.5,0.55,0.6,0.65,0.7,0.75,0.8,0.85,0.9,0.95,1,1.05,1.1,1.15,1.2,1.25,1.3,1.35,1.4,1.45,1.5,1.55,1.6,1.65,1.7,1.75,1.8,1.85,1.9,1.95,2,2.25,2.5,2.75,3,3.25,3.5,3.75,4|slider|dynamic|no|untested
texture_distance_buildings|texture_distance_buildings|Textures||0.25,0.3,0.35,0.4,0.45,0.5,0.55,0.6,0.65,0.7,0.75,0.8,0.85,0.9,0.95,1,1.05,1.1,1.15,1.2,1.25,1.3,1.35,1.4,1.45,1.5,1.55,1.6,1.65,1.7,1.75,1.8,1.85,1.9,1.95,2,2.25,2.5,2.75,3,3.25,3.5,3.75,4|slider|dynamic|no|untested
texture_distance_objects|texture_distance_objects|Textures||0.25,0.3,0.35,0.4,0.45,0.5,0.55,0.6,0.65,0.7,0.75,0.8,0.85,0.9,0.95,1,1.05,1.1,1.15,1.2,1.25,1.3,1.35,1.4,1.45,1.5,1.55,1.6,1.65,1.7,1.75,1.8,1.85,1.9,1.95,2,2.25,2.5,2.75,3,3.25,3.5,3.75,4|slider|dynamic|no|untested
texture_distance_hd_models|texture_distance_hd_models|Textures||0.25,0.3,0.35,0.4,0.45,0.5,0.55,0.6,0.65,0.7,0.75,0.8,0.85,0.9,0.95,1,1.05,1.1,1.15,1.2,1.25,1.3,1.35,1.4,1.45,1.5,1.55,1.6,1.65,1.7,1.75,1.8,1.85,1.9,1.95,2,2.25,2.5,2.75,3,3.25,3.5,3.75,4|slider|dynamic|no|untested
texture_distance_lone_hd|texture_distance_lone_hd|Textures||0.25,0.3,0.35,0.4,0.45,0.5,0.55,0.6,0.65,0.7,0.75,0.8,0.85,0.9,0.95,1,1.05,1.1,1.15,1.2,1.25,1.3,1.35,1.4,1.45,1.5,1.55,1.6,1.65,1.7,1.75,1.8,1.85,1.9,1.95,2,2.25,2.5,2.75,3,3.25,3.5,3.75,4|slider|dynamic|no|untested
texture_distance_distant|texture_distance_distant|Textures||0.5,1,1.5,2,3,4,8|slider|dynamic|no|untested
texture_distance_far_1|texture_distance_far_1|Textures||1,2,3,4,6,8,16|slider|dynamic|no|untested
texture_distance_far_2|texture_distance_far_2|Textures||2,4,6,8,12,16,32|slider|dynamic|no|untested
texture_distance_far_3|texture_distance_far_3|Textures||4,8,12,16,24,32,64|slider|dynamic|no|untested
texture_distance_far_4|texture_distance_far_4|Textures||8,16,24,32,48,64,128|slider|dynamic|no|untested
small_cull_threshold|small_cull_threshold|Textures||0,0.25,0.5,0.75,1,1.25,1.5,1.75,2,2.25,2.5,2.75,3,3.25,3.5,3.75,4|slider|dynamic|no|untested
texture_upgrades_a_frame|texture_upgrades_a_frame|Textures||1,2,3,4,5,10,15,20,25,30,35,40|slider|dynamic|no|untested
texture_streaming_quality|texture_streaming_quality|Textures||low,medium,high,ultra|picker|dynamic|no|untested
people_texture_limit|people_texture_limit|Textures||low,medium,high,ultra|picker|dynamic|no|untested
people_props_texture_limit|people_props_texture_limit|Textures||low,medium,high,ultra|picker|dynamic|no|untested
vehicle_lod_bias|vehicle_lod_bias|Textures||-1,-0.9,-0.8,-0.7,-0.6,-0.5,-0.4,-0.3,-0.2,-0.1,0,0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9,1|slider|dynamic|no|untested
vehicle_texture_limit|vehicle_texture_limit|Textures||low,medium,high,ultra|picker|dynamic|no|untested
weapon_texture_limit|weapon_texture_limit|Textures||low,medium,high,ultra|picker|dynamic|no|untested
texture_level_bias|texture_level_bias|Textures||-2,-1.9,-1.8,-1.7,-1.6,-1.5,-1.4,-1.3,-1.2,-1.1,-1,-0.9,-0.8,-0.7,-0.6,-0.5,-0.4,-0.3,-0.2,-0.1,0,0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9,1|slider|dynamic|no|untested
volumetrics_quality|volumetrics_quality|Water and volumetrics||low,medium,high,ultra|picker|dynamic|no|untested
water_quality|water_quality|Water and volumetrics||low,medium,high,ultra|picker|dynamic|no|untested
volumetrics_lighting_quality|volumetrics_lighting_quality|Water and volumetrics||low,medium,high,ultra|picker|dynamic|no|untested
volumetrics_raymarch_resolution_unclamped|volumetrics_raymarch_resolution_unclamped|Water and volumetrics||off,on|switch|dynamic|no|untested
water_lighting_quality|water_lighting_quality|Water and volumetrics||low,medium,high,ultra|picker|dynamic|no|untested
water_reflection_res_x|water_reflection_res_x|Water and volumetrics||256,512,1024,2048|slider|dynamic|no|untested
water_reflection_res_y|water_reflection_res_y|Water and volumetrics||128,256,512,1024|slider|dynamic|no|untested
water_reflection_ssr|water_reflection_ssr|Water and volumetrics||off,on|switch|dynamic|no|untested
water_simulation_quality|water_simulation_quality|Water and volumetrics||low,medium,high,ultra|picker|dynamic|no|untested
water_surface_wave_sim_quality|water_surface_wave_sim_quality|Water and volumetrics||low,medium,high,ultra|picker|dynamic|no|untested
water_tessellation_quality|water_tessellation_quality|Water and volumetrics||low,medium,high,ultra|picker|dynamic|no|untested";

/// The nine rows of larp's F10 menu the launcher cannot set before the start.
const LEFT_OUT: [&str; 9] = [
    "heap",
    "panel_shown",
    "graphics_preset",
    "ResetDefaults",
    "Export settings",
    "Import settings",
    "Recommend settings for my PC",
    "Restart game",
    "Rebindable actions",
];

struct Want {
    key: &'static str,
    name: &'static str,
    group: &'static str,
    section: Option<&'static str>,
    choices: Vec<&'static str>,
    control: &'static str,
    default: &'static str,
    next_start: bool,
    saved: &'static str,
}

fn wants() -> Vec<Want> {
    FIXTURE
        .lines()
        .map(|line| {
            let cells: Vec<&str> = line.split('|').collect();
            assert_eq!(cells.len(), 9, "{line}");
            Want {
                key: cells[0],
                name: cells[1],
                group: cells[2],
                section: (!cells[3].is_empty()).then_some(cells[3]),
                choices: cells[4].split(',').collect(),
                control: cells[5],
                default: cells[6],
                next_start: cells[7] == "yes",
                saved: cells[8],
            }
        })
        .collect()
}

fn control_name(control: Control) -> &'static str {
    match control {
        Control::Switch => "switch",
        Control::Slider => "slider",
        Control::Picker => "picker",
    }
}

fn saved_name(saved: Destination) -> &'static str {
    match saved {
        Destination::Picture => "picture",
        Destination::Untested => "untested",
        Destination::Layer => "layer",
        Destination::MenuStyle => "menu_style",
        Destination::Controls => "controls",
    }
}

fn default_matches(want: &str, got: DefaultValue) -> bool {
    match got {
        DefaultValue::Choice(value) => want.strip_prefix('=') == Some(value),
        DefaultValue::Own(value) => want.strip_prefix("own:") == Some(value),
        DefaultValue::Dynamic | DefaultValue::FollowsProfile => want == "dynamic",
    }
}

#[test]
fn the_f10_table_is_the_one_the_research_checked() {
    let wants = wants();
    assert_eq!(wants.len(), 159);
    assert_eq!(
        wants.iter().filter(|want| want.group == "Quality").count(),
        26
    );
    assert_eq!(
        wants.iter().filter(|want| want.group == "Shadows").count(),
        15
    );
    assert_eq!(
        wants.iter().filter(|want| want.group == "Textures").count(),
        25
    );
    assert_eq!(
        wants.iter().filter(|want| want.saved == "picture").count(),
        44
    );
    assert_eq!(
        wants.iter().filter(|want| want.saved == "untested").count(),
        76
    );
    assert_eq!(
        wants
            .iter()
            .filter(|want| want.saved == "menu_style")
            .count(),
        32
    );
    assert_eq!(
        wants.iter().filter(|want| want.saved == "controls").count(),
        7
    );
    assert_eq!(
        wants
            .iter()
            .filter(|want| want.group == "Water and volumetrics")
            .count(),
        11
    );
    let next: Vec<&str> = wants
        .iter()
        .filter(|want| want.next_start)
        .map(|want| want.key)
        .collect();
    assert_eq!(
        next,
        [
            "console",
            "resolution",
            "stretch",
            "hdr",
            "hdr_peak_nits",
            "heat_haze",
            "depth_of_field",
            "game_language",
            "weather_fix",
            "weather_rain_sky",
            "native_kbm",
            "controls",
            "prompts",
            "ds_triggers",
            "advisor",
            "perf_overlay",
            "stream_budget",
            "card_budget",
            "nvapi_cvv",
            "dlss_preset",
            "lamp_contact_shadows",
            "fg_backend",
            "mfg_unlocker",
            "bvh_quality",
            "lamp_shadow_reach",
            "rt_local_shadows",
            "shadow_alpha_tinted_shadows",
            "shadow_long_shadows",
            "shadow_particle_shadows",
        ]
    );

    let table: Vec<_> = ALLOWED
        .iter()
        .filter_map(|allowed| allowed.f10.as_ref().map(|f10| (allowed, f10)))
        .collect();
    assert_eq!(table.len(), 159);
    for (want, (allowed, got)) in wants.iter().zip(&table) {
        assert_eq!(got.key, want.key, "{}", want.key);
        assert_eq!(allowed.name, want.name, "{}", want.key);
        assert_eq!(got.heading.group(), want.group, "{}", want.key);
        assert_eq!(got.heading.section(), want.section, "{}", want.key);
        assert_eq!(got.choices, want.choices.as_slice(), "{}", want.key);
        assert_eq!(control_name(got.control()), want.control, "{}", want.key);
        assert!(default_matches(want.default, got.default), "{}", want.key);
        assert_eq!(got.next_start, want.next_start, "{}", want.key);
        assert_eq!(saved_name(got.saved), want.saved, "{}", want.key);
        assert!(!got.label.is_empty(), "{}", want.key);
        assert!(!allowed.harmless.is_empty(), "{}", want.key);
    }
}

#[test]
fn every_f10_option_takes_its_choices_and_default_alone() {
    for allowed in ALLOWED {
        let Some(f10) = &allowed.f10 else {
            continue;
        };
        for &value in f10.choices {
            let setting = Setting::new(allowed.name, value)
                .unwrap_or_else(|fault| panic!("{}/{value}: {fault}", allowed.name));
            assert_eq!((setting.name(), setting.value()), (allowed.name, value));
            assert_eq!(
                setting.allowed().expect("on the table").place,
                allowed.place
            );
        }
        let setting = Setting::new(allowed.name, "default").expect("default is on every option");
        assert_eq!(
            (setting.name(), setting.value(), setting.is_default()),
            (allowed.name, "default", true)
        );
        for bad in ["not-a-value", "", "default "] {
            assert_eq!(
                Setting::new(allowed.name, bad),
                Err(Fault::Value {
                    name: allowed.name,
                    value: bad.to_owned(),
                }),
                "{}/{}",
                allowed.name,
                bad
            );
        }
    }
}

#[test]
fn left_out_rows_stay_out_of_the_table() {
    for name in LEFT_OUT {
        assert_eq!(
            Setting::new(name, "1"),
            Err(Fault::UnknownSetting(name.to_owned())),
            "{name}"
        );
    }
    assert_eq!(
        Setting::new("recommend_prompt", "ask"),
        Err(Fault::UnknownSetting("recommend_prompt".to_owned()))
    );
    let offered: Vec<&str> = wants().iter().map(|want| want.key).collect();
    for name in LEFT_OUT {
        assert!(!offered.contains(&name), "{name}");
    }
}

#[test]
fn launch_names_keep_their_route_and_new_options_are_file_only() {
    let resolution = Setting::new("LARP_RESOLUTION", "3840x1200").expect("larp's choice");
    assert_eq!(resolution.place(), Place::Variable);
    assert_eq!(
        resolution
            .allowed()
            .expect("on the table")
            .f10
            .as_ref()
            .expect("on the F10 table")
            .key,
        "resolution"
    );
    for value in ["0", "1", "off", "on"] {
        assert_eq!(
            Setting::new("LARP_HDR", value)
                .expect("still on the table")
                .place(),
            Place::Variable,
            "{value}"
        );
    }
    assert_eq!(
        ALLOWED
            .iter()
            .filter(|allowed| allowed.place == Place::Variable)
            .count(),
        44
    );
    assert_eq!(
        ALLOWED
            .iter()
            .filter(|allowed| allowed.place == Place::Argument)
            .count(),
        3
    );
    assert_eq!(
        ALLOWED
            .iter()
            .filter(|allowed| allowed.place == Place::File)
            .count(),
        143
    );
    for name in [
        "LARP_DLSS_PATH",
        "LARP_WINE_NO_SPARSE",
        "WINEDLLOVERRIDES",
        "LARP_KEEP_GRAPHICS_PIPELINES",
        "--execute",
    ] {
        assert_eq!(
            Setting::new(name, "1"),
            Err(Fault::UnknownSetting(name.to_owned())),
            "{name}"
        );
    }
}
