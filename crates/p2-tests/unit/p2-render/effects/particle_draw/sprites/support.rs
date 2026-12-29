pub(crate) fn fill_sprites(mesh: &mut Mesh, sprites: &[SpriteParticle]) {
    let mut positions = Vec::with_capacity(sprites.len() * 4);
    let mut normals = Vec::with_capacity(sprites.len() * 4);
    let mut uvs = Vec::with_capacity(sprites.len() * 4);
    let mut next_uvs = Vec::with_capacity(sprites.len() * 4);
    let mut colors = Vec::with_capacity(sprites.len() * 4);
    let mut indices = Vec::with_capacity(sprites.len() * 6);
    for sprite in sprites {
        let center = Vec3::from(to_bevy(sprite.location));
        let (up, right) = (Vec3::from(to_bevy(sprite.up)), Vec3::from(to_bevy(sprite.right)));
        let [red, green, blue, alpha] = sprite.color.map(|c| f32::from(c) / 255.0);
        let ([u0, v0, u1, v1], [n0, m0, n1, m1], alpha) = match sprite.blend {
            Some((next, factor)) => (sprite.uv, next, f32::from(factor) / 255.0),
            None => (sprite.uv, sprite.uv, alpha),
        };
        let base = positions.len() as u32;
        positions.extend([center - up - right, center - up + right, center + up + right, center + up - right].map(|corner| corner.to_array()));
        normals.extend([up.cross(right).normalize_or_zero().to_array(); 4]);
        uvs.extend([[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
        next_uvs.extend([[n0, m0], [n1, m0], [n1, m1], [n0, m1]]);
        colors.extend([[red, green, blue, alpha]; 4]);
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    if positions.is_empty() {
        positions.extend([[0.0; 3]; 4]);
        normals.extend([[0.0, 1.0, 0.0]; 4]);
        uvs.extend([[0.0; 2]; 4]);
        next_uvs.extend([[0.0; 2]; 4]);
        colors.extend([[0.0; 4]; 4]);
        indices.extend([0, 1, 2, 0, 2, 3]);
    }
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, next_uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));
}
