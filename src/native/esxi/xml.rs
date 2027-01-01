//! Just enough XML for vSphere's SOAP messages: a small tree for answers, and a writer that escapes for requests.
use super::super::Fail;
use quick_xml::{
    Reader, XmlVersion,
    escape::escape,
    events::{BytesStart, Event},
};
use std::fmt::Write;

/// One element of an answer, without namespaces.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Node {
    pub name: String,
    /// The `xsi:type`, or the `type` of a reference to a managed object.
    pub ty: String,
    pub text: String,
    pub kids: Vec<Node>,
}
static NONE: std::sync::LazyLock<Node> = std::sync::LazyLock::new(Node::default);

impl Node {
    /// The element at a path such as `summary.config.name`, or an empty one.
    pub fn at(&self, path: &str) -> &Node {
        let mut n = self;
        for p in path.split('.') {
            match n.kids.iter().find(|k| k.name == p) {
                Some(k) => n = k,
                None => return &NONE,
            }
        }
        n
    }
    pub fn is_none(&self) -> bool {
        self.name.is_empty()
    }
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.kids.iter().filter(move |k| k.name == name)
    }
    pub fn str(&self, path: &str) -> &str {
        &self.at(path).text
    }
    pub fn opt(&self, path: &str) -> Option<&str> {
        Some(self.str(path)).filter(|s| !s.is_empty())
    }
    pub fn int(&self, path: &str) -> Option<i64> {
        self.str(path).parse().ok()
    }
    pub fn flag(&self, path: &str) -> Option<bool> {
        match self.str(path) {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        }
    }
    /// Writes the element again, so that a device that was read can be sent back changed.
    pub fn write(&self, w: &mut W) {
        let open = match self.ty.as_str() {
            "" => String::new(),
            // References carry their type without a prefix.
            t if self.kids.is_empty() && !self.text.is_empty() && !t.starts_with("xsd:") && t.starts_with(|c: char| c.is_uppercase()) && is_ref(t) => {
                format!(" type=\"{}\"", escape(t))
            }
            t => format!(" xsi:type=\"{}\"", escape(t)),
        };
        let _ = write!(w.0, "<{}{open}>", self.name);
        if self.kids.is_empty() {
            w.0.push_str(&escape(&self.text));
        }
        for k in &self.kids {
            k.write(w);
        }
        let _ = write!(w.0, "</{}>", self.name);
    }
}
fn is_ref(t: &str) -> bool {
    matches!(
        t,
        "VirtualMachine"
            | "HostSystem"
            | "Network"
            | "Datastore"
            | "ResourcePool"
            | "Folder"
            | "Datacenter"
            | "ComputeResource"
            | "VirtualMachineSnapshot"
            | "Task"
            | "DistributedVirtualPortgroup"
            | "OpaqueNetwork"
            | "HttpNfcLease"
    )
}

fn start(e: &BytesStart<'_>) -> Result<Node, Fail> {
    let mut n = Node { name: e.local_name().as_ref().to_string(), ..Default::default() };
    for a in e.attributes() {
        let a = a.map_err(bad)?;
        // `xsi:type` names a class, and a plain `type` is what a reference points to. Values of properties have both, in
        // any order, and then the class is only "a reference".
        let plain = a.key.prefix().is_none();
        if a.key.local_name().as_ref() == "type" && (plain || n.ty.is_empty()) {
            let v = a.normalized_value(XmlVersion::Implicit1_0).map_err(bad)?;
            let v = v.as_ref();
            n.ty = match v.split_once(':') {
                Some(("xsd", _)) | None => v.to_string(),
                Some((_, t)) => t.to_string(),
            };
        }
    }
    Ok(n)
}
fn bad(e: impl std::fmt::Display) -> Fail {
    Fail::new("vmware", format!("The host sent an answer that cannot be read: {e}"))
}

pub fn parse(data: &[u8]) -> Result<Node, Fail> {
    let data = String::from_utf8_lossy(data);
    let mut r = Reader::from_str(&data);
    let mut open: Vec<Node> = vec![Node::default()];
    loop {
        match r.read_event().map_err(bad)? {
            Event::Start(e) => {
                if open.len() > 200 {
                    return Err(bad("too deep"));
                }
                open.push(start(&e)?);
            }
            Event::Empty(e) => {
                let n = start(&e)?;
                open.last_mut().expect("the root").kids.push(n);
            }
            Event::End(_) => {
                let mut n = open.pop().ok_or_else(|| bad("unbalanced"))?;
                if !n.kids.is_empty() {
                    n.text.clear();
                }
                open.last_mut().ok_or_else(|| bad("unbalanced"))?.kids.push(n);
            }
            Event::Text(t) => open.last_mut().expect("the root").text.push_str(&t.xml10_content()),
            Event::CData(t) => open.last_mut().expect("the root").text.push_str(&t.xml10_content()),
            Event::GeneralRef(e) => {
                let name = e.xml10_content();
                let c = match e.resolve_char_ref().map_err(bad)? {
                    Some(c) => c.to_string(),
                    None => quick_xml::escape::resolve_predefined_entity(&name).ok_or_else(|| bad("unknown entity"))?.to_string(),
                };
                open.last_mut().expect("the root").text.push_str(&c);
            }
            Event::DocType(_) => return Err(bad("it has a document type")),
            Event::Eof => break,
            _ => {}
        }
    }
    match (open.pop(), open.is_empty()) {
        (Some(mut root), true) if !root.kids.is_empty() => Ok(root.kids.swap_remove(0)),
        _ => Err(bad("it is not complete")),
    }
}

/// Writes a request. vSphere wants the elements in the order of its schema.
#[derive(Default)]
pub struct W(pub String);
impl W {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(f: impl FnOnce(&mut W)) -> String {
        let mut w = W::default();
        f(&mut w);
        w.0
    }
    pub fn t(&mut self, name: &str, v: impl std::fmt::Display) -> &mut Self {
        let _ = write!(self.0, "<{name}>{}</{name}>", escape(v.to_string().as_str()));
        self
    }
    pub fn maybe(&mut self, name: &str, v: Option<impl std::fmt::Display>) -> &mut Self {
        if let Some(v) = v {
            self.t(name, v);
        }
        self
    }
    pub fn el(&mut self, name: &str, f: impl FnOnce(&mut W)) -> &mut Self {
        let _ = write!(self.0, "<{name}>");
        f(self);
        let _ = write!(self.0, "</{name}>");
        self
    }
    pub fn typed(&mut self, name: &str, ty: &str, f: impl FnOnce(&mut W)) -> &mut Self {
        let _ = write!(self.0, "<{name} xsi:type=\"{ty}\">");
        f(self);
        let _ = write!(self.0, "</{name}>");
        self
    }
    pub fn mor(&mut self, name: &str, m: &super::Mor) -> &mut Self {
        let _ = write!(self.0, "<{name} type=\"{}\">{}</{name}>", escape(m.ty.as_str()), escape(m.id.as_str()));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes() {
        let n = parse(br#"<?xml version="1.0"?><a:x xmlns:a="u" xmlns:xsi="i"><obj type="VirtualMachine" xsi:type="ManagedObjectReference">1</obj><d xsi:type="VirtualDisk"><key>2000</key><label>a &amp; b &#233;</label></d><d/></a:x>"#).unwrap();
        assert_eq!((n.name.as_str(), n.at("obj").ty.as_str(), n.str("obj")), ("x", "VirtualMachine", "1"));
        assert_eq!((n.at("d").ty.as_str(), n.int("d.key"), n.str("d.label")), ("VirtualDisk", Some(2000), "a & b é"));
        assert!(n.at("d.nope.deeper").is_none() && n.opt("nope").is_none());
        assert_eq!(n.all("d").count(), 2);
        assert_eq!(W::new(|w| n.at("d").write(w)), "<d xsi:type=\"VirtualDisk\"><key>2000</key><label>a &amp; b é</label></d>");
        assert_eq!(W::new(|w| n.at("obj").write(w)), "<obj type=\"VirtualMachine\">1</obj>");
        assert_eq!(
            W::new(|w| {
                w.t("name", "<&\"x");
            }),
            "<name>&lt;&amp;&quot;x</name>"
        );
    }

    #[test]
    fn refuses_what_is_not_an_answer() {
        for bad in ["", "<a>", "<a></b>", "<!DOCTYPE a [<!ENTITY x \"y\">]><a>&x;</a>", "<a>&x;</a>", "text"] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad}");
        }
        let deep = "<a>".repeat(5000) + &"</a>".repeat(5000);
        assert!(parse(deep.as_bytes()).is_err());
    }
}
