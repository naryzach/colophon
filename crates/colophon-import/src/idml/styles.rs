//! Paragraph, character and object styles (`Resources/Styles.xml`) and the attribute bags
//! IDML uses everywhere: XML attributes plus the `<Properties>` children that carry values
//! that are not plain attributes (`Leading`, `AppliedFont`, `BasedOn`, ...).

use roxmltree::{Document, Node};
use std::collections::HashMap;

pub type Props = HashMap<String, String>;
/// Named child elements of an object (`TextFramePreference`, `DropShadowSetting`, ...) as bags.
pub type Kids = HashMap<String, Props>;

/// Attributes of `n` plus its simple `<Properties>` children. Children that carry attributes
/// instead of text contribute them as `Child.Attr`.
pub fn props_of(n: Node) -> Props {
    let mut m = Props::new();
    for a in n.attributes() {
        m.insert(a.name().to_string(), a.value().to_string());
    }
    if let Some(p) = n.children().find(|c| c.is_element() && c.tag_name().name() == "Properties") {
        for c in p.children().filter(|c| c.is_element()) {
            let name = c.tag_name().name();
            let elements: Vec<Node> = c.children().filter(|x| x.is_element()).collect();
            if elements.is_empty() {
                let t = c.text().unwrap_or("").trim();
                if !t.is_empty() {
                    m.insert(name.to_string(), t.to_string());
                }
            } else if elements.iter().all(|e| e.tag_name().name() == "ListItem") {
                // Lists of numbers (`InsetSpacing`): space-separated.
                let items: Vec<&str> = elements.iter().filter_map(|e| e.text()).map(str::trim).collect();
                m.insert(name.to_string(), items.join(" "));
            }
            for a in c.attributes() {
                if a.name() != "type" {
                    m.insert(format!("{name}.{}", a.name()), a.value().to_string());
                }
            }
        }
    }
    m
}

/// Child elements of an item as named bags. `TransparencySetting` is flattened so
/// `BlendingSetting`, `DropShadowSetting`, `FillTransparencySetting` ... are top level.
pub fn kids_of(n: Node) -> Kids {
    let mut k = Kids::new();
    collect_kids(n, &mut k);
    k
}

fn collect_kids(n: Node, k: &mut Kids) {
    for c in n.children().filter(|c| c.is_element()) {
        let name = c.tag_name().name();
        match name {
            "TransparencySetting" => collect_kids(c, k),
            "Properties" | "PathGeometry" | "Image" | "PDF" | "EPS" | "PICT" | "WMF" | "ImportedPage" | "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "TextFrame" | "Group" | "Button" | "Table" => {}
            _ => {
                k.entry(name.to_string()).or_default().extend(props_of(c));
            }
        }
    }
}

#[derive(Debug, Default)]
struct Raw {
    props: Props,
    kids: Kids,
    based_on: Option<String>,
}

#[derive(Debug, Default)]
pub struct StyleSheet {
    para: HashMap<String, Raw>,
    chr: HashMap<String, Raw>,
    obj: HashMap<String, Raw>,
}

const NOT_INHERITED: &[&str] = &["Self", "Name", "Imported", "KeyboardShortcut", "NextStyle", "BasedOn"];

impl StyleSheet {
    pub fn parse(xml: Option<&str>) -> StyleSheet {
        let mut s = StyleSheet::default();
        let Some(doc) = xml.and_then(|x| Document::parse(x).ok()) else { return s };
        for n in doc.root_element().descendants().filter(|n| n.is_element()) {
            let map = match n.tag_name().name() {
                "ParagraphStyle" => &mut s.para,
                "CharacterStyle" => &mut s.chr,
                "ObjectStyle" => &mut s.obj,
                _ => continue,
            };
            let Some(id) = n.attribute("Self") else { continue };
            let mut props = props_of(n);
            let based_on = props.remove("BasedOn").filter(|b| !b.is_empty());
            map.insert(id.to_string(), Raw { props, kids: kids_of(n), based_on });
        }
        s
    }

    pub fn para(&self, id: &str) -> Props {
        resolve(&self.para, id, "ParagraphStyle/").0
    }

    pub fn chr(&self, id: &str) -> Props {
        resolve(&self.chr, id, "CharacterStyle/").0
    }

    pub fn obj(&self, id: &str) -> (Props, Kids) {
        resolve(&self.obj, id, "ObjectStyle/")
    }

    /// Display name of a paragraph style (`Heading 1`), empty when unknown.
    pub fn para_name(&self, id: &str) -> String {
        let n = |m: &HashMap<String, Raw>, i: &str| m.get(i).and_then(|r| r.props.get("Name").cloned());
        n(&self.para, id).or_else(|| n(&self.para, &format!("ParagraphStyle/{id}"))).unwrap_or_default()
    }
}

fn resolve(map: &HashMap<String, Raw>, id: &str, prefix: &str) -> (Props, Kids) {
    let mut chain: Vec<&Raw> = vec![];
    let mut cur = Some(id.to_string());
    while let Some(c) = cur.take() {
        if chain.len() > 24 {
            break;
        }
        let Some(r) = map.get(&c).or_else(|| map.get(&format!("{prefix}{c}"))) else { break };
        if chain.iter().any(|x| std::ptr::eq(*x, r)) {
            break;
        }
        chain.push(r);
        cur = r.based_on.clone();
    }
    let mut props = Props::new();
    let mut kids = Kids::new();
    for r in chain.iter().rev() {
        for (k, v) in &r.props {
            if !NOT_INHERITED.contains(&k.as_str()) {
                props.insert(k.clone(), v.clone());
            }
        }
        for (name, bag) in &r.kids {
            kids.entry(name.clone()).or_default().extend(bag.clone());
        }
    }
    if let Some(r) = chain.first()
        && let Some(n) = r.props.get("Name")
    {
        props.insert("Name".into(), n.clone());
    }
    (props, kids)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STYLES: &str = r##"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="10.0">
 <RootParagraphStyleGroup Self="u64">
  <ParagraphStyle Self="ParagraphStyle/$ID/[No paragraph style]" Name="$ID/[No paragraph style]" PointSize="12" Justification="LeftAlign" FillColor="Color/Black">
   <Properties><Leading type="enumeration">Auto</Leading><AppliedFont type="string">Minion Pro</AppliedFont></Properties>
  </ParagraphStyle>
  <ParagraphStyleGroup Self="ParagraphStyleGroup/Heads" Name="Heads">
   <ParagraphStyle Self="ParagraphStyle/Heads%3aH1" Name="H1" PointSize="24" FontStyle="Bold" SpaceAfter="6">
    <Properties><BasedOn type="object">ParagraphStyle/$ID/[No paragraph style]</BasedOn><Leading type="unit">28</Leading></Properties>
   </ParagraphStyle>
  </ParagraphStyleGroup>
 </RootParagraphStyleGroup>
 <RootCharacterStyleGroup Self="u65">
  <CharacterStyle Self="CharacterStyle/Strong" Name="Strong" FontStyle="Bold"/>
 </RootCharacterStyleGroup>
 <RootObjectStyleGroup Self="u75">
  <ObjectStyle Self="ObjectStyle/$ID/[None]" Name="$ID/[None]" FillColor="Swatch/None" StrokeWeight="0"/>
  <ObjectStyle Self="ObjectStyle/Card" Name="Card" FillColor="Color/u9" StrokeWeight="2">
   <Properties><BasedOn type="object">ObjectStyle/$ID/[None]</BasedOn></Properties>
   <TextFramePreference TextColumnCount="2" TextColumnGutter="12"/>
   <TransparencySetting><DropShadowSetting Mode="Drop" XOffset="3"/></TransparencySetting>
  </ObjectStyle>
 </RootObjectStyleGroup>
</idPkg:Styles>"##;

    #[test]
    fn paragraph_styles_inherit_and_override() {
        let s = StyleSheet::parse(Some(STYLES));
        let h1 = s.para("ParagraphStyle/Heads%3aH1");
        assert_eq!(h1["PointSize"], "24");
        assert_eq!(h1["FontStyle"], "Bold");
        assert_eq!(h1["Justification"], "LeftAlign");
        assert_eq!(h1["AppliedFont"], "Minion Pro");
        assert_eq!(h1["Leading"], "28");
        assert_eq!(h1["Name"], "H1");
        assert!(!h1.contains_key("BasedOn"));
        assert_eq!(s.para_name("ParagraphStyle/Heads%3aH1"), "H1");
    }

    #[test]
    fn unknown_styles_resolve_to_nothing_and_cycles_terminate() {
        let s = StyleSheet::parse(Some(STYLES));
        assert!(s.para("ParagraphStyle/Missing").is_empty());
        let cyc = StyleSheet::parse(Some(r#"<r><ParagraphStyle Self="a" PointSize="9"><Properties><BasedOn>b</BasedOn></Properties></ParagraphStyle><ParagraphStyle Self="b"><Properties><BasedOn>a</BasedOn></Properties></ParagraphStyle></r>"#));
        assert_eq!(cyc.para("a")["PointSize"], "9");
    }

    #[test]
    fn character_and_object_styles() {
        let s = StyleSheet::parse(Some(STYLES));
        assert_eq!(s.chr("CharacterStyle/Strong")["FontStyle"], "Bold");
        let (p, k) = s.obj("ObjectStyle/Card");
        assert_eq!(p["FillColor"], "Color/u9");
        assert_eq!(p["StrokeWeight"], "2");
        assert_eq!(k["TextFramePreference"]["TextColumnCount"], "2");
        assert_eq!(k["DropShadowSetting"]["Mode"], "Drop");
    }
}
