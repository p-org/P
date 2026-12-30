"""Tests of the service layer: callbacks, resources and compile-output parsing."""

import sys
import unittest
from pathlib import Path

PROJECT_ROOT = Path(__file__).parent.parent
sys.path.insert(0, str(PROJECT_ROOT / "src"))

from core.services.base import EventCallback, ResourceLoader
from core.services.compilation import CompilationService


class TestEventCallback(unittest.TestCase):
    """Test event callback system"""
    
    def test_default_callbacks_use_logger(self):
        """Test that default callbacks don't raise exceptions"""
        cb = EventCallback()
        # These should not raise
        cb.status("Test status")
        cb.progress("Step", 1, 10)
        cb.error("Test error")
        cb.warning("Test warning")
    
    def test_custom_callbacks(self):
        """Test custom callback functions"""
        statuses = []
        errors = []
        
        cb = EventCallback(
            on_status=lambda msg: statuses.append(msg),
            on_error=lambda msg: errors.append(msg)
        )
        
        cb.status("Status 1")
        cb.status("Status 2")
        cb.error("Error 1")
        
        self.assertEqual(statuses, ["Status 1", "Status 2"])
        self.assertEqual(errors, ["Error 1"])


class TestResourceLoader(unittest.TestCase):
    """Test resource loader"""
    
    def setUp(self):
        self.loader = ResourceLoader(PROJECT_ROOT / "resources")
    
    def test_load_existing_file(self):
        """Test loading an existing resource file"""
        # This file should exist
        try:
            content = self.loader.load_context("about_p.txt")
            self.assertIsInstance(content, str)
            self.assertGreater(len(content), 0)
        except FileNotFoundError:
            self.skipTest("Resource file not found")
    
    def test_load_nonexistent_file(self):
        """Test loading non-existent file raises error"""
        with self.assertRaises(FileNotFoundError):
            self.loader.load("nonexistent_file_12345.txt")
    
    def test_cache_behavior(self):
        """Test that caching works"""
        try:
            # Load twice
            content1 = self.loader.load_context("about_p.txt")
            content2 = self.loader.load_context("about_p.txt")
            self.assertEqual(content1, content2)
            
            # Clear cache and reload
            self.loader.clear_cache()
            content3 = self.loader.load_context("about_p.txt")
            self.assertEqual(content1, content3)
        except FileNotFoundError:
            self.skipTest("Resource file not found")


class TestCompilationService(unittest.TestCase):
    """Test compilation service"""
    
    def test_parse_error(self):
        """Test parsing compilation error messages"""
        service = CompilationService()
        
        output = """
Building project...
/path/to/file.p(10, 5): error: undefined event 'eTest'
Build failed.
"""
        
        error = service.parse_error(output)
        self.assertIsNotNone(error)
        self.assertEqual(error.file_path, "/path/to/file.p")
        self.assertEqual(error.line_number, 10)
        self.assertEqual(error.column_number, 5)
        self.assertIn("undefined event", error.message)
    
    def test_parse_no_error(self):
        """Test parsing output with no errors"""
        service = CompilationService()
        
        output = "Build succeeded."
        error = service.parse_error(output)
        self.assertIsNone(error)
    
    def test_get_all_errors(self):
        """Test getting all errors from output"""
        service = CompilationService()
        
        output = """
/path/file1.p(10, 5): error: error 1
/path/file2.p(20, 10): error: error 2
/path/file3.p(30, 15): warning: warning 1
"""
        
        errors = service.get_all_errors(output)
        self.assertEqual(len(errors), 3)
        self.assertEqual(errors[0].file_path, "/path/file1.p")
        self.assertEqual(errors[1].file_path, "/path/file2.p")
        self.assertEqual(errors[2].error_type, "warning")


if __name__ == "__main__":
    unittest.main()
