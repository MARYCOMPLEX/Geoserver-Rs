//! Hierarchical RBAC role model and user groups with cycle detection (`ACL-01`, `ACL-02`).

use gs_kernel::{GsError, GsResult, RoleId, SecurityPrincipal};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Standard built-in role constants (`ACL-02`).
pub mod builtin_roles {
    use gs_kernel::SecurityPrincipal;

    pub const ADMINISTRATOR: &str = SecurityPrincipal::ROLE_ADMIN;
    pub const WORKSPACE_ADMIN: &str = "ROLE_WORKSPACE_ADMIN";
    pub const EDITOR: &str = "ROLE_EDITOR";
    pub const VIEWER: &str = "ROLE_VIEWER";
    pub const AUTHENTICATED: &str = SecurityPrincipal::ROLE_AUTHENTICATED;
    pub const ANONYMOUS: &str = SecurityPrincipal::ROLE_ANONYMOUS;
}

/// Role definition supporting single-parent hierarchical inheritance (`ACL-01`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleDefinition {
    pub id: RoleId,
    pub name: String,
    pub parent_role: Option<String>,
    pub description: Option<String>,
}

impl RoleDefinition {
    #[must_use]
    pub fn new(name: impl Into<String>, parent_role: Option<String>) -> Self {
        Self {
            id: RoleId::new(),
            name: name.into(),
            parent_role,
            description: None,
        }
    }
}

/// Group mapping a group name to a set of granted roles (`ACL-01`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupDefinition {
    pub name: String,
    pub roles: BTreeSet<String>,
    pub description: Option<String>,
}

impl GroupDefinition {
    #[must_use]
    pub fn new(name: impl Into<String>, roles: impl IntoIterator<Item = String>) -> Self {
        Self {
            name: name.into(),
            roles: roles.into_iter().collect(),
            description: None,
        }
    }
}

/// Role inheritance DAG and group-to-role resolver (`ACL-01`, `ACL-02`).
///
/// Inheritance semantics: if `ROLE_SENIOR_EDITOR` has parent `ROLE_EDITOR`,
/// and `ROLE_EDITOR` has parent `ROLE_VIEWER`, then a user with `ROLE_SENIOR_EDITOR`
/// effectively holds `{ROLE_SENIOR_EDITOR, ROLE_EDITOR, ROLE_VIEWER}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoleHierarchy {
    roles: BTreeMap<String, RoleDefinition>,
    groups: BTreeMap<String, GroupDefinition>,
}

impl RoleHierarchy {
    /// Construct a hierarchy pre-populated with standard built-in GeoServer-RS roles.
    #[must_use]
    pub fn with_builtins() -> Self {
        let mut h = Self::default();
        let _ = h.add_role(RoleDefinition::new(builtin_roles::VIEWER, None));
        let _ = h.add_role(RoleDefinition::new(
            builtin_roles::EDITOR,
            Some(builtin_roles::VIEWER.to_owned()),
        ));
        let _ = h.add_role(RoleDefinition::new(
            builtin_roles::WORKSPACE_ADMIN,
            Some(builtin_roles::EDITOR.to_owned()),
        ));
        let _ = h.add_role(RoleDefinition::new(
            builtin_roles::ADMINISTRATOR,
            Some(builtin_roles::WORKSPACE_ADMIN.to_owned()),
        ));
        h
    }

    /// Register or update a role definition, rejecting any inheritance cycle.
    pub fn add_role(&mut self, def: RoleDefinition) -> GsResult<()> {
        if def.name.trim().is_empty() {
            return Err(GsError::Validation {
                message: "role name must not be empty".to_owned(),
                locator: Some("role.name".to_owned()),
            });
        }
        if let Some(ref parent) = def.parent_role {
            if parent == &def.name {
                return Err(GsError::Validation {
                    message: format!("role '{}' cannot inherit from itself", def.name),
                    locator: Some("role.parent_role".to_owned()),
                });
            }
            // Walk ancestors of `parent` to verify `def.name` is not already an ancestor.
            let mut cursor = Some(parent.as_str());
            let mut visited = BTreeSet::new();
            while let Some(curr) = cursor {
                if curr == def.name {
                    return Err(GsError::Validation {
                        message: format!(
                            "role inheritance cycle detected involving '{}' and '{}'",
                            def.name, parent
                        ),
                        locator: Some("role.parent_role".to_owned()),
                    });
                }
                if !visited.insert(curr.to_owned()) {
                    break;
                }
                cursor = self
                    .roles
                    .get(curr)
                    .and_then(|r| r.parent_role.as_deref());
            }
        }
        self.roles.insert(def.name.clone(), def);
        Ok(())
    }

    /// Register or update a user group.
    pub fn add_group(&mut self, group: GroupDefinition) -> GsResult<()> {
        if group.name.trim().is_empty() {
            return Err(GsError::Validation {
                message: "group name must not be empty".to_owned(),
                locator: Some("group.name".to_owned()),
            });
        }
        self.groups.insert(group.name.clone(), group);
        Ok(())
    }

    /// Expand a principal's direct roles, group roles, and transitive inherited parent roles.
    #[must_use]
    pub fn effective_roles(&self, principal: &SecurityPrincipal) -> BTreeSet<String> {
        let mut effective = BTreeSet::new();
        let mut queue: Vec<String> = principal.roles.iter().cloned().collect();

        for group_name in &principal.groups {
            if let Some(group) = self.groups.get(group_name) {
                for r in &group.roles {
                    queue.push(r.clone());
                }
            }
        }

        while let Some(role) = queue.pop() {
            if !effective.insert(role.clone()) {
                continue;
            }
            if let Some(parent) = self.roles.get(&role).and_then(|d| d.parent_role.as_ref()) {
                if !effective.contains(parent) {
                    queue.push(parent.clone());
                }
            }
        }

        effective
    }

    /// Returns `true` if `principal` holds `target_role` directly or via group/role inheritance.
    #[must_use]
    pub fn has_effective_role(&self, principal: &SecurityPrincipal, target_role: &str) -> bool {
        self.effective_roles(principal).contains(target_role)
    }

    /// Return all registered role definitions.
    #[must_use]
    pub fn roles(&self) -> &BTreeMap<String, RoleDefinition> {
        &self.roles
    }

    /// Return all registered group definitions.
    #[must_use]
    pub fn groups(&self) -> &BTreeMap<String, GroupDefinition> {
        &self.groups
    }
}
