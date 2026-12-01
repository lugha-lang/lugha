//! What a linked WebAssembly module imports: read from its import section,
//! so a module that would need its host for something (the C library
//! reaching a clock or a file) is refused after the link instead of being
//! handed to a host that gives it nothing.

/// The imports of the WebAssembly module `bytes`, each `module.name`, in
/// order; `None` when `bytes` isn't a module lughac can read.
pub fn imports(bytes: &[u8]) -> Option<Vec<String>> {
    let mut at = Reader { bytes, at: 0 };
    if at.take(8)? != b"\0asm\x01\0\0\0" {
        return None;
    }
    while at.at < bytes.len() {
        let id = at.byte()?;
        let size = usize::try_from(at.leb()?).ok()?;
        let body = at.take(size)?;
        // Section 2 holds the imports; there is at most one.
        if id == 2 {
            return import_names(body);
        }
    }
    Some(Vec::new())
}

/// The names in an import section's body.
fn import_names(body: &[u8]) -> Option<Vec<String>> {
    let mut at = Reader { bytes: body, at: 0 };
    let count = at.leb()?;
    let mut names = Vec::new();
    for _ in 0..count {
        let module = at.name()?;
        let name = at.name()?;
        names.push(format!("{module}.{name}"));
        // What is imported: a function (its type), a table, a memory or a
        // global, each with its own description to skip.
        match at.byte()? {
            0 => {
                at.leb()?;
            }
            1 => {
                at.byte()?;
                at.limits()?;
            }
            2 => at.limits()?,
            3 => {
                at.take(2)?;
            }
            4 => {
                at.byte()?;
                at.leb()?;
            }
            _ => return None,
        }
    }
    Some(names)
}

/// A place in a module's bytes.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let taken = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    /// An unsigned LEB128 number of up to 64 bits.
    fn leb(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            value |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    fn name(&mut self) -> Option<String> {
        let len = usize::try_from(self.leb()?).ok()?;
        Some(String::from_utf8_lossy(self.take(len)?).into_owned())
    }

    /// A table's or memory's limits: a flag, the least, and the most when
    /// the flag says there is one.
    fn limits(&mut self) -> Option<()> {
        let flag = self.byte()?;
        self.leb()?;
        if flag & 1 != 0 {
            self.leb()?;
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::imports;

    const HEADER: &[u8] = b"\0asm\x01\0\0\0";

    fn module(sections: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut bytes = HEADER.to_vec();
        for (id, body) in sections {
            bytes.push(*id);
            bytes.push(u8::try_from(body.len()).unwrap());
            bytes.extend(body);
        }
        bytes
    }

    fn name(text: &str) -> Vec<u8> {
        let mut bytes = vec![u8::try_from(text.len()).unwrap()];
        bytes.extend(text.as_bytes());
        bytes
    }

    #[test]
    fn a_module_with_no_import_section_imports_nothing() {
        // A type section only: one function type, () -> ().
        let bytes = module(&[(1, vec![1, 0x60, 0, 0])]);
        assert_eq!(imports(&bytes), Some(Vec::new()));
        assert_eq!(imports(HEADER), Some(Vec::new()));
    }

    #[test]
    fn each_import_is_named_by_its_module_and_name() {
        let mut body = vec![3];
        body.extend(name("wasi_snapshot_preview1"));
        body.extend(name("fd_write"));
        body.extend([0, 0]);
        body.extend(name("env"));
        body.extend(name("memory"));
        body.extend([2, 1, 1, 2]);
        body.extend(name("env"));
        body.extend(name("g"));
        body.extend([3, 0x7f, 0]);
        let bytes = module(&[(1, vec![1, 0x60, 0, 0]), (2, body)]);
        assert_eq!(
            imports(&bytes).unwrap(),
            ["wasi_snapshot_preview1.fd_write", "env.memory", "env.g"]
        );
    }

    #[test]
    fn what_isnt_a_module_is_unreadable() {
        assert_eq!(imports(b"\x7fELF\x02\x01\x01\0"), None);
        assert_eq!(imports(b"\0asm"), None);
        // An import section cut short.
        let bytes = module(&[(2, vec![2, 3, b'e'])]);
        assert_eq!(imports(&bytes), None);
    }
}
