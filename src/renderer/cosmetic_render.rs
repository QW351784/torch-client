//! Draws locally installed cosmetic items on players.
//!
//! Items come from the folder named by `TORCH_COSMETICS_LOCAL` (or Horizon's
//! `HORIZON_COSMETICS_LOCAL`): every player wears the first local item of each
//! slot, mirroring Horizon's local transport. No cosmetics service or account
//! is contacted. Each bone-attached root is a shared mesh whose vertices are
//! posed on the CPU every frame and a child of the matching player bone; the
//! aura and companion ride the player's model root.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use glam::{Mat3, Mat4, Vec3};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use crate::cosmetics::{Bone, Item, Local, Part, Pose, Slot, pose_matrix};
use crate::entities::quads::QuadMesh;
use crate::renderer::entity_material::{ALPHA_CUTOUT, EntityLook, EntityMaterial, EntityMesh, LightMode, Lit};

/// Marks a spawned cosmetic model node.
#[derive(Component)]
pub struct RigCosmetic;

struct PreparedRoot {
    bone: Bone,
    mesh: Handle<Mesh>,
}

struct PreparedItem {
    item: Arc<Item>,
    texture: Handle<Image>,
    roots: Vec<PreparedRoot>,
    transparent: bool,
}

/// Local cosmetics loaded from disk and their shared mesh/texture handles.
#[derive(Resource, Default)]
pub struct CosmeticRuntime {
    loaded: bool,
    started: Option<Instant>,
    items: Vec<PreparedItem>,
}

impl CosmeticRuntime {
    fn prepare(
        &mut self,
        images: &mut Assets<Image>,
        meshes: &mut Assets<Mesh>,
    ) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        if !crate::cosmetics::enabled() {
            return;
        }
        let Some(dir) = crate::cosmetics::local_dir() else {
            return;
        };
        let local = Local::new(dir);
        let worn = local.worn();
        for item in worn.iter() {
            if matches!(
                item.slot,
                Slot::NameTag | Slot::Trail | Slot::Emote
            ) || item.vertices == 0
            {
                continue;
            }
            let rest = HashMap::new();
            let base = item_base(item);
            let mut roots = Vec::new();
            for (bone, root) in item.roots() {
                let mesh = build_mesh_from_poses(root, &rest, base);
                if mesh.count_vertices() == 0 {
                    continue;
                }
                let handle = meshes.add(mesh);
                roots.push(PreparedRoot { bone, mesh: handle });
            }
            if !roots.is_empty() {
                let transparent = item.slot == Slot::Aura;
                let mut rgba = item.texture.rgba.clone();
                if let Some(aura) = &item.aura {
                    let alpha = aura.alpha.clamp(0.0, 1.0);
                    for pixel in rgba.chunks_exact_mut(4) {
                        pixel[3] = (f32::from(pixel[3]) * alpha).round() as u8;
                    }
                }
                let texture = images.add(crate::renderer::rgba_image(
                    item.texture.width,
                    item.texture.height,
                    rgba,
                    RenderAssetUsages::RENDER_WORLD,
                ));
                self.items.push(PreparedItem {
                    item: Arc::clone(item),
                    texture,
                    roots,
                    transparent,
                });
            }
        }
        if !self.items.is_empty() {
            self.started = Some(Instant::now());
            info!(
                "cosmetics: {} local item(s) loaded from the local folder",
                self.items.len()
            );
        }
    }

    /// Loads local items once and refreshes their animated meshes.
    pub fn frame(&mut self, images: &mut Assets<Image>, meshes: &mut Assets<Mesh>) {
        self.prepare(images, meshes);
        if self.items.is_empty() {
            return;
        }
        let ticks = self
            .started
            .map_or(0.0, |s| s.elapsed().as_secs_f32() * 20.0);
        let mut poses = HashMap::new();
        for prepared in &self.items {
            poses.clear();
            prepared
                .item
                .animate(ticks, |name, pose| {
                    poses.insert(name.to_owned(), pose);
                });
            let base = item_base(&prepared.item);
            for ((_, root), slot) in prepared.item.roots().zip(&prepared.roots) {
                if let Some(mut mesh) = meshes.get_mut(&slot.mesh) {
                    *mesh = build_mesh_from_poses(root, &poses, base);
                }
            }
        }
    }

}

/// Spawns one shared node per root on a player rig. Called once per rig.
pub(crate) fn spawn_nodes(
    runtime: &CosmeticRuntime,
    rig_parts: &[Entity; 6],
    flip: Entity,
    lit: Lit,
    entity_materials: &mut Assets<EntityMaterial>,
    commands: &mut Commands,
    cosmetic_materials: &mut Vec<Handle<EntityMaterial>>,
) {
    for prepared in &runtime.items {
        let mode = crate::entities::unlit_light_mode(LightMode::Cardinal);
        let material = entity_materials.add(if prepared.transparent {
            EntityMaterial::new(
                Some(prepared.texture.clone()),
                mode,
                AlphaMode::Blend,
                ALPHA_CUTOUT,
                lit,
                0,
            )
        } else {
            EntityMaterial::cutout(Some(prepared.texture.clone()), mode, lit)
        });
        cosmetic_materials.push(material.clone());
        let on_bone = !matches!(prepared.item.slot, Slot::Companion | Slot::Aura);
        for root in &prepared.roots {
            let parent = if on_bone {
                rig_parts[part_index(root.bone)]
            } else {
                flip
            };
            let entity = commands
                .spawn((
                    EntityMesh(root.mesh.clone()),
                    EntityLook(material.clone()),
                    Transform::IDENTITY,
                    Visibility::Inherited,
                    RigCosmetic,
                    Name::new(format!("cosmetic_{}", prepared.item.id)),
                ))
                .id();
            commands.entity(parent).add_child(entity);
        }
    }
}

fn part_index(bone: Bone) -> usize {
    match bone {
        Bone::Head => 0,
        Bone::Body => 1,
        Bone::RightArm => 2,
        Bone::LeftArm => 3,
        Bone::RightLeg => 4,
        Bone::LeftLeg => 5,
    }
}

fn item_base(item: &Item) -> Mat4 {
    match item.slot {
        Slot::Companion => {
            let anchor = item
                .companion
                .as_ref()
                .map_or([0.0; 3], |companion| companion.anchor);
            Mat4::from_translation(Vec3::from(anchor))
        }
        // The middle of the feet, 24 pixels under the neck.
        Slot::Aura => Mat4::from_translation(Vec3::Y * 24.0),
        _ => Mat4::IDENTITY,
    }
}

fn build_mesh_from_poses(root: &Part, poses: &HashMap<String, Pose>, base: Mat4) -> Mesh {
    let mut out = QuadMesh::new();
    append_part(root, base, poses, &mut out);
    out.finish()
}

fn append_part(part: &Part, parent: Mat4, poses: &HashMap<String, Pose>, out: &mut QuadMesh) {
    let pose = poses.get(&part.name).copied().unwrap_or(part.pose);
    let matrix = parent * pose_matrix(pose);
    let normal_matrix = Mat3::from_mat4(matrix).inverse().transpose();
    for face in &part.faces {
        let normal = (normal_matrix * Vec3::from(face.normal))
            .normalize_or_zero()
            .to_array();
        let mut corners = [[0.0; 3]; 4];
        let mut uvs = [[0.0; 2]; 4];
        for (i, vertex) in face.vertices.iter().enumerate() {
            let p = matrix.transform_point3(Vec3::new(vertex[0], vertex[1], vertex[2]));
            corners[i] = p.to_array();
            uvs[i] = [vertex[3], vertex[4]];
        }
        out.quad(corners, uvs, normal);
    }
    for child in &part.children {
        append_part(child, matrix, poses, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bone_maps_to_torch_player_part_order() {
        assert_eq!(part_index(Bone::Head), 0);
        assert_eq!(part_index(Bone::Body), 1);
        assert_eq!(part_index(Bone::RightArm), 2);
        assert_eq!(part_index(Bone::LeftArm), 3);
        assert_eq!(part_index(Bone::RightLeg), 4);
        assert_eq!(part_index(Bone::LeftLeg), 5);
    }

    #[test]
    fn empty_runtime_has_no_items() {
        let runtime = CosmeticRuntime::default();
        assert!(runtime.items.is_empty());
    }
}