using System;
using UnityEngine;

/// <summary>
/// A map from the fantasy map maker. Put this folder in your project, put a game data folder under
/// Assets, then right-click that folder and choose "Import fantasy map".
/// Points in the data are in map units from the top left. ToWorld turns them into positions.
/// </summary>
public class FantasyMap : MonoBehaviour
{
    public TextAsset json;
    public Texture2D land;
    /// <summary>One mask per entry in Data.grounds.</summary>
    public Texture2D[] masks;
    public float unitsPerMapUnit = 0.01f;

    MapData data;
    public MapData Data => data ??= JsonUtility.FromJson<MapData>(json.text);

    public Vector3 ToWorld(Vector2 at) => transform.TransformPoint(ToLocal(at));
    public Vector3 ToLocal(Vector2 at) => new Vector3(at.x, Data.height - at.y, 0) * unitsPerMapUnit;

    public Vector2 ToMap(Vector3 world)
    {
        Vector3 p = transform.InverseTransformPoint(world) / unitsPerMapUnit;
        return new Vector2(p.x, Data.height - p.y);
    }

    static float Read(Texture2D mask, Vector2 at, MapData d)
    {
        // Beyond the edge there is nothing.
        if (at.x < 0 || at.y < 0 || at.x > d.width || at.y > d.height) return 0;
        return mask.GetPixelBilinear(at.x / d.width, 1 - at.y / d.height).r;
    }

    public bool IsLand(Vector3 world) => Read(land, ToMap(world), Data) > 0.5f;

    /// <summary>The ground texture or color that covers most of a point, or null off the map.</summary>
    public Ground GroundAt(Vector3 world)
    {
        Vector2 at = ToMap(world);
        Ground best = null;
        float most = 0;
        for (int i = 0; i < masks.Length; i++)
        {
            float share = Read(masks[i], at, Data);
            if (share > most) (best, most) = (Data.grounds[i], share);
        }
        return best;
    }

    // ---- map.json, with the same names ----

    [Serializable] public class MapData
    {
        public string format, name, map_version, ground, land;
        public int version, mask_width, mask_height;
        public float width, height;
        public Ground[] grounds;
        public Picture[] images;
        public Stamp[] stamps;
        public Line[] lines;
        public Region[] shapes;
        public Label[] labels;
        public Note[] notes;
        public Place[] places;
        public Grid[] grids;
    }

    [Serializable] public class Fill
    {
        public string texture, color;
        public float texture_size, rotation, hue, saturation, brightness, contrast;
        public Vector2 offset;
    }

    [Serializable] public class Ground : Fill { public string layer, mask; }
    [Serializable] public class Picture { public string name, kind, file; public int width, height; }

    [Serializable] public class Item
    {
        public int id, group_id, draw_order;
        public string name, layer, group;
        public float opacity;
    }

    [Serializable] public class Stamp : Item
    {
        public string image, blend;
        public Vector2 at;
        public float width, height, rotation, shadow, blur, hue, saturation, brightness, contrast;
        public bool flip_x, flip_y, clip_to_land;
    }

    [Serializable] public class Line : Item
    {
        /// <summary>path is the curve as drawn; points are the ones it was drawn through.</summary>
        public Vector2[] points, path;
        public bool closed, clip_to_land;
        public string style, image, outline_color;
        public float width, start_width, end_width, outline_width, dash, gap;
        public Fill fill;
    }

    [Serializable] public class Outline { public Vector2[] points; }

    [Serializable] public class Region : Item
    {
        /// <summary>One outline inside another is a hole.</summary>
        public Outline[] outlines;
        public Fill fill;
        public float fill_opacity, outline_width;
        public string outline_color, outline_style;
        public bool clip_to_land;
    }

    [Serializable] public class Label : Item
    {
        public string text, style, font, color, outline_color, align;
        public Vector2 at;
        public float rotation, curve, size, outline_width, shadow, spacing, line_height;
        public bool bold, italic, capitals;
    }

    [Serializable] public class Note : Item { public string title, body, color; public Vector2 at; }
    [Serializable] public class Place { public string name; public Vector2[] outline; }
    [Serializable] public class Grid { public string name, shape, color; public float size, line_width; public Vector2 offset; }
}
