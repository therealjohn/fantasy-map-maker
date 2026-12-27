using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using UnityEditor;
using UnityEngine;

/// <summary>Turns a game data folder into a prefab: ground, stamps, lines, areas and labels.</summary>
public static class FantasyMapImporter
{
    const string Menu = "Assets/Import fantasy map";
    /// <summary>One Unity unit is this many map units.</summary>
    const float Scale = 100;

    static string Chosen => Selection.activeObject ? AssetDatabase.GetAssetPath(Selection.activeObject) : "";

    [MenuItem(Menu, true)] static bool CanImport() => File.Exists(Chosen + "/map.json");
    [MenuItem(Menu)] static void ImportChosen() => EditorGUIUtility.PingObject(Import(Chosen));

    /// <summary>Import again after exporting again: the prefab is replaced, and scenes using it follow.</summary>
    public static GameObject Import(string folder)
    {
        AssetDatabase.ImportAsset(folder, ImportAssetOptions.ImportRecursive | ImportAssetOptions.ForceSynchronousImport);
        var json = AssetDatabase.LoadAssetAtPath<TextAsset>(folder + "/map.json");
        var data = JsonUtility.FromJson<FantasyMap.MapData>(json.text);
        if (data.format != "fantasy-map-maker" || data.version != 1)
            throw new Exception($"{folder}/map.json is not game data this importer can read (version {data.version})");

        var kinds = data.images.Where(i => i.file != "").ToDictionary(i => i.name);
        AssetDatabase.StartAssetEditing();
        try
        {
            Prepare($"{folder}/{data.ground}", TextureImporterType.Sprite, data.mask_width / (data.width / Scale));
            foreach (string mask in data.grounds.Select(g => g.mask).Append(data.land)) Prepare($"{folder}/{mask}", TextureImporterType.Default, 0);
            foreach (var i in kinds.Values) Prepare($"{folder}/{i.file}", i.kind == "stamp" ? TextureImporterType.Sprite : TextureImporterType.Default, 100);
        }
        finally { AssetDatabase.StopAssetEditing(); }

        string made = folder + "/Imported";
        if (!AssetDatabase.IsValidFolder(made)) AssetDatabase.CreateFolder(folder, "Imported");
        var root = new GameObject(data.name);
        try
        {
            var map = root.AddComponent<FantasyMap>();
            map.json = json;
            map.unitsPerMapUnit = 1 / Scale;
            map.land = AssetDatabase.LoadAssetAtPath<Texture2D>($"{folder}/{data.land}");
            map.masks = data.grounds.Select(g => AssetDatabase.LoadAssetAtPath<Texture2D>($"{folder}/{g.mask}")).ToArray();

            var ground = Child(root.transform, "Ground").gameObject.AddComponent<SpriteRenderer>();
            ground.sprite = AssetDatabase.LoadAssetAtPath<Sprite>($"{folder}/{data.ground}");
            ground.transform.localPosition = map.ToLocal(new Vector2(data.width, data.height) / 2);
            ground.sortingOrder = short.MinValue;

            var plain = AssetDatabase.GetBuiltinExtraResource<Material>("Sprites-Default.mat");
            var holders = new Dictionary<string, Transform>();
            Transform Holder(FantasyMap.Item o)
            {
                string key = o.group_id == 0 ? o.layer : $"{o.layer}/{o.group_id}";
                if (holders.TryGetValue(key, out var t)) return t;
                if (!holders.TryGetValue(o.layer, out var layer)) holders[o.layer] = layer = Child(root.transform, o.layer);
                return holders[key] = o.group_id == 0 ? layer : Child(layer, o.group == "" ? "Group" : o.group);
            }

            foreach (var s in data.stamps)
            {
                if (!kinds.TryGetValue(s.image, out var picture)) continue;
                var r = Child(Holder(s), s.name == "" ? s.image : s.name).gameObject.AddComponent<SpriteRenderer>();
                r.sprite = AssetDatabase.LoadAssetAtPath<Sprite>($"{folder}/{picture.file}");
                r.transform.localPosition = map.ToLocal(s.at);
                r.transform.localRotation = Quaternion.Euler(0, 0, -s.rotation);
                if (r.sprite) r.transform.localScale = new Vector3(s.width / Scale / r.sprite.bounds.size.x, s.height / Scale / r.sprite.bounds.size.y, 1);
                (r.flipX, r.flipY, r.sortingOrder) = (s.flip_x, s.flip_y, Order(s, 1));
                r.color = new Color(1, 1, 1, s.opacity);
            }

            foreach (var l in data.lines)
            {
                var holder = Child(Holder(l), l.name == "" ? "Line" : l.name);
                Material material = plain;
                if (l.fill.color == "" && kinds.TryGetValue(l.fill.texture, out var picture))
                {
                    string path = $"{made}/line-{l.fill.texture.Replace('/', '-')}.mat";
                    material = AssetDatabase.LoadAssetAtPath<Material>(path);
                    if (!material) AssetDatabase.CreateAsset(material = new Material(plain) { mainTexture = AssetDatabase.LoadAssetAtPath<Texture2D>($"{folder}/{picture.file}") }, path);
                }
                var path3 = l.path.Select(map.ToLocal).ToArray();
                if (l.outline_width > 0) Stroke(holder, "Outline", path3, l.closed, l.start_width + 2 * l.outline_width, l.end_width + 2 * l.outline_width, Paint(l.outline_color, l.opacity), plain, Order(l, 0));
                Stroke(holder, "Line", path3, l.closed, l.start_width, l.end_width, Paint(l.fill.color, l.opacity), material, Order(l, 1));
            }

            foreach (var a in data.shapes)
            {
                var holder = Child(Holder(a), a.name == "" ? "Area" : a.name);
                var area = Area(holder, a.outlines.Select(o => o.points), map);
                var mesh = area.CreateMesh(false, false);
                if (mesh && a.fill_opacity > 0)
                {
                    mesh.colors = Enumerable.Repeat(Paint(a.fill.color, a.opacity * a.fill_opacity), mesh.vertexCount).ToArray();
                    string path = $"{made}/area-{a.id}.asset";
                    AssetDatabase.DeleteAsset(path);
                    AssetDatabase.CreateAsset(mesh, path);
                    holder.gameObject.AddComponent<MeshFilter>().sharedMesh = mesh;
                    var r = holder.gameObject.AddComponent<MeshRenderer>();
                    (r.sharedMaterial, r.sortingOrder) = (plain, Order(a, 0));
                }
                if (a.outline_width > 0)
                    foreach (var o in a.outlines) Stroke(holder, "Outline", o.points.Select(map.ToLocal).ToArray(), true, a.outline_width, a.outline_width, Paint(a.outline_color, a.opacity), plain, Order(a, 1));
            }

            var font = Resources.GetBuiltinResource<Font>("LegacyRuntime.ttf");
            foreach (var l in data.labels)
            {
                var t = Child(Holder(l), l.name == "" ? l.text : l.name).gameObject.AddComponent<TextMesh>();
                t.transform.localPosition = map.ToLocal(l.at);
                t.transform.localRotation = Quaternion.Euler(0, 0, -l.rotation);
                (t.font, t.fontSize, t.characterSize) = (font, 64, l.size / Scale * 10 / 64);
                (t.text, t.color, t.lineSpacing) = (l.capitals ? l.text.ToUpper() : l.text, Paint(l.color, l.opacity), l.line_height / 1.2f);
                t.fontStyle = l.bold && l.italic ? FontStyle.BoldAndItalic : l.bold ? FontStyle.Bold : l.italic ? FontStyle.Italic : FontStyle.Normal;
                (t.anchor, t.alignment) = l.align == "left" ? (TextAnchor.MiddleLeft, TextAlignment.Left) : l.align == "right" ? (TextAnchor.MiddleRight, TextAlignment.Right) : (TextAnchor.MiddleCenter, TextAlignment.Center);
                var r = t.GetComponent<MeshRenderer>();
                (r.sharedMaterial, r.sortingOrder) = (font.material, Order(l, 1));
            }

            // Named places become trigger areas, so that a game can tell when something enters one.
            if (data.places.Length > 0)
            {
                var places = Child(root.transform, "Places");
                foreach (var p in data.places) Area(Child(places, p.name), new[] { p.outline }, map);
            }
            return PrefabUtility.SaveAsPrefabAsset(root, $"{made}/{Path.GetFileName(folder)}.prefab");
        }
        finally { UnityEngine.Object.DestroyImmediate(root); }
    }

    static Transform Child(Transform parent, string name)
    {
        var t = new GameObject(name).transform;
        t.SetParent(parent, false);
        return t;
    }

    static int Order(FantasyMap.Item o, int part) => Mathf.Min(o.draw_order * 2 + part - 32000, short.MaxValue);

    static Color Paint(string hex, float opacity)
    {
        if (hex == "" || !ColorUtility.TryParseHtmlString(hex, out var c)) c = Color.white;
        c.a = opacity;
        return c;
    }

    static void Stroke(Transform parent, string name, Vector3[] path, bool closed, float start, float end, Color color, Material material, int order)
    {
        var r = Child(parent, name).gameObject.AddComponent<LineRenderer>();
        (r.useWorldSpace, r.loop, r.alignment, r.numCapVertices, r.numCornerVertices) = (false, closed, LineAlignment.TransformZ, 4, 4);
        (r.startWidth, r.endWidth, r.startColor, r.endColor) = (start / Scale, end / Scale, color, color);
        (r.sharedMaterial, r.sortingOrder, r.textureMode) = (material, order, LineTextureMode.Tile);
        r.positionCount = path.Length;
        r.SetPositions(path);
    }

    static PolygonCollider2D Area(Transform at, IEnumerable<Vector2[]> outlines, FantasyMap map)
    {
        var c = at.gameObject.AddComponent<PolygonCollider2D>();
        var all = outlines.ToArray();
        (c.isTrigger, c.pathCount) = (true, all.Length);
        for (int i = 0; i < all.Length; i++) c.SetPath(i, all[i].Select(p => (Vector2)map.ToLocal(p)).ToArray());
        return c;
    }

    static void Prepare(string path, TextureImporterType type, float pixelsPerUnit)
    {
        if (AssetImporter.GetAtPath(path) is not TextureImporter t) throw new Exception($"{path} is missing");
        bool mask = pixelsPerUnit == 0;
        t.textureType = type;
        if (type == TextureImporterType.Sprite) (t.spriteImportMode, t.spritePixelsPerUnit, t.alphaIsTransparency) = (SpriteImportMode.Single, pixelsPerUnit, true);
        // Masks are numbers, not colors, and the game reads them.
        (t.isReadable, t.sRGBTexture, t.mipmapEnabled) = (mask, !mask, !mask);
        if (mask) t.textureCompression = TextureImporterCompression.Uncompressed;
        (t.wrapMode, t.npotScale, t.maxTextureSize) = (type == TextureImporterType.Sprite || mask ? TextureWrapMode.Clamp : TextureWrapMode.Repeat, TextureImporterNPOTScale.None, 8192);
        t.SaveAndReimport();
    }
}
