import unittest

from tools.check import find_violations


class Architecture(unittest.TestCase):
    def setUp(self):
        self.core = {"id": "core", "name": "hamownia-core", "dependencies": []}
        self.core["manifest_path"] = "crates/core/Cargo.toml"
        self.node = {"id": "core", "deps": []}
        self.metadata = {
            "packages": [self.core],
            "workspace_members": ["core"],
            "resolve": {"nodes": [self.node]},
        }

    def test_inactive_internal_dependency_must_point_to_workspace_member(self):
        dep = {"name": "hamownia-core", "rename": "engine", "kind": None, "optional": True}
        infra = {
            "id": "infra",
            "name": "hamownia-infrastructure",
            "manifest_path": "crates/infra/Cargo.toml",
            "dependencies": [dep],
        }
        self.metadata["packages"].append(infra)
        self.metadata["workspace_members"].append("infra")
        self.metadata["resolve"]["nodes"].append({"id": "infra", "deps": []})

        error = {"hamownia-infrastructure -> non-workspace hamownia-core"}
        self.assertEqual(find_violations(self.metadata), error)
        dep["path"] = "external/core"
        self.assertEqual(find_violations(self.metadata), error)
        dep["path"] = "crates/core"
        self.assertEqual(find_violations(self.metadata), set())
        self.metadata["workspace_members"].remove("core")
        self.assertEqual(find_violations(self.metadata), error)

    def test_inactive_serial_port_dependency(self):
        self.core["dependencies"].append(
            {"name": "serialport", "rename": "port", "kind": None, "optional": True}
        )
        self.assertEqual(find_violations(self.metadata), {"hamownia-core -> serialport (normal)"})

    def test_resolved_gui_dependency(self):
        self.metadata["packages"].append({"id": "gui", "name": "egui"})
        self.node["deps"].append({"pkg": "gui", "dep_kinds": [{"kind": None}]})
        self.assertEqual(find_violations(self.metadata), {"hamownia-core -> egui (normal)"})

    def test_proptest_only_in_dev_dependencies(self):
        dep = {"name": "proptest", "kind": "dev"}
        self.core["dependencies"].append(dep)
        self.assertEqual(find_violations(self.metadata), set())
        dep["kind"] = None
        self.assertEqual(find_violations(self.metadata), {"hamownia-core -> proptest (normal)"})
