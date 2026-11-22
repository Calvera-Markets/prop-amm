//! Locate and read a compiled program ELF.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{constants::PROGRAM_ELF_SUFFIX, error::HarnessError};

fn elf_file_name(program_name: &str) -> String {
    let mut name = String::from(program_name);
    name.push_str(PROGRAM_ELF_SUFFIX);
    name
}

/// Resolve the program ELF path from an explicit file or a search list.
pub fn resolve_program_elf(
    program_name: &str,
    elf_path: Option<&Path>,
    search_dirs: &[PathBuf],
) -> Result<PathBuf, HarnessError> {
    match elf_path {
        Some(path) => {
            if path.is_file() {
                Ok(path.to_path_buf())
            } else {
                Err(HarnessError::ProgramElfMissing {
                    path: path.to_path_buf(),
                })
            }
        }
        None => find_program_elf(program_name, search_dirs),
    }
}

/// Search `search_dirs` for `{program_name}.so`.
pub fn find_program_elf(
    program_name: &str,
    search_dirs: &[PathBuf],
) -> Result<PathBuf, HarnessError> {
    let file_name = elf_file_name(program_name);
    let mut found: Option<PathBuf> = None;
    let mut i = 0;
    while i < search_dirs.len() {
        if found.is_none() {
            let candidate = search_dirs[i].join(&file_name);
            if candidate.is_file() {
                found = Some(candidate);
            }
        }
        i += 1;
    }
    match found {
        Some(path) => Ok(path),
        None => Err(HarnessError::ProgramElfNotFound {
            file_name,
            searched: search_dirs.to_vec(),
        }),
    }
}

/// Read ELF bytes from `path`.
pub fn read_program_elf(path: &Path) -> Result<Vec<u8>, HarnessError> {
    match fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(error) => Err(HarnessError::ProgramElfRead {
            path: path.to_path_buf(),
            message: error.to_string(),
        }),
    }
}

/// Read an environment directory when the variable is set.
pub fn env_search_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}
