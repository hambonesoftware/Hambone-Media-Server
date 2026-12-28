"""Self-tests: ensure the acceptance gate cannot mistake missing evidence for success."""
import copy
import unittest
from flagship_gate import classify, evaluate, read_manifest

class GateTests(unittest.TestCase):
    def setUp(self):
        self.obj, self.digest = read_manifest()
        self.commit = "a" * 40
        self.reports = [{"schema":1,"group":g,"commit":self.commit,"manifest_sha256":self.digest,
                         "platform":"Windows" if g=="windows" else "Linux",
                         "run_id":"42","run_attempt":"1",
                         "results":{s["id"]:{"state":"pass","detail":"test-only evidence"} for s in specs}}
                        for g,specs in self.obj["groups"].items()]

    def check(self, reports=None, strict=False):
        return evaluate(self.obj,self.digest,self.commit,self.reports if reports is None else reports,
                        strict,"42","1")

    def test_all_candidate_checks_pass_but_scope_gaps_block_release(self):
        # A synthetic unresolved requirement keeps this self-test useful even after all real gaps close.
        self.obj["features"].append({"id":"gate_selftest_gap","state":"gap","remaining":"synthetic gap","evidence":[]})
        errors,gaps,conditional=self.check()
        self.assertFalse(errors)
        self.assertTrue(gaps)
        self.assertTrue(gaps)
        errors,_,_=self.check(strict=True)
        self.assertTrue(any("feature gaps" in e for e in errors))

    def test_stale_commit_manifest_attempt_missing_or_duplicate_report_rejected(self):
        for key,value in [("commit","b"*40),("manifest_sha256","invalid"),("run_attempt","2")]:
            with self.subTest(key=key):
                reports=copy.deepcopy(self.reports);reports[0][key]=value
                self.assertTrue(self.check(reports)[0])
        self.assertTrue(self.check(self.reports[:-1])[0])
        self.assertTrue(self.check(self.reports+[self.reports[0]])[0])

    def test_missing_failed_skipped_and_wrong_platform_rejected(self):
        for value in ["fail","skip"]:
            reports=copy.deepcopy(self.reports);reports[0]["results"]["rust_linux"]["state"]=value
            self.assertTrue(self.check(reports)[0])
        reports=copy.deepcopy(self.reports);del reports[0]["results"]["rust_linux"]
        self.assertTrue(self.check(reports)[0])
        reports=copy.deepcopy(self.reports);next(r for r in reports if r["group"]=="windows")["platform"]="Linux"
        self.assertTrue(self.check(reports)[0])

    def test_python_exit_zero_is_not_sufficient(self):
        spec={"kind":"python"}
        for output in ("", "SKIP: missing Windows GUI", "PASS: test\nSKIP: required step", "PASS: a\nPASS: b"):
            self.assertFalse(classify(spec,0,output)[0])
        self.assertFalse(classify(spec,1,"PASS: test")[0])
        self.assertTrue(classify(spec,0,"fixture setup\nPASS: real test")[0])

    def test_cargo_zero_tests_or_unexecuted_named_test_rejected(self):
        spec={"kind":"cargo","required_tests":["required_case"]}
        self.assertFalse(classify(spec,0,"test result: ok. 0 passed; 0 failed")[0])
        self.assertFalse(classify(spec,0,"test other_case ... ok\ntest result: ok. 1 passed")[0])
        self.assertTrue(classify(spec,0,"test module::tests::required_case ... ok\ntest result: ok. 1 passed; 0 failed")[0])

if __name__ == "__main__":
    unittest.main()
