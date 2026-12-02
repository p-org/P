using System;
using System.IO;
using System.Linq;
using NUnit.Framework;
using Plang.Compiler;
using Plang.Compiler.Backend;

namespace UnitTests
{
    /// <summary>
    /// Foreign code cannot be suspended, so the sends and creates it requests take their
    /// scheduling points right after the foreign call returns: generated code brackets each
    /// foreign call with BeginForeignCall / EndForeignCallAsync, which makes its callers async.
    /// Monitor code cannot send or create, so it stays synchronous and is not bracketed.
    /// </summary>
    [TestFixture]
    public class ForeignCallCodegenTest
    {
        private const string Model = @"
event eA: int;

fun Foreign(): int;

fun GlobalCallsForeign(): int {
  var x: int;
  x = Foreign();
  return x;
}

spec Watch observes eA {
  var y: int;
  start state S {
    on eA do (v: int) {
      y = GlobalCallsForeign();
      Foreign();
    }
  }
}

machine Main {
  var z: int;
  start state Init {
    entry {
      CallsForeign();
      z = CallsGlobal();
    }
  }
  fun CallsForeign() { Foreign(); }
  fun CallsGlobal(): int { return GlobalCallsForeign(); }
}

test tc [main=Main]: assert Watch in { Main };
";

        /// <summary>
        /// The arguments of the foreign call send and create: that P code must run as P code.
        /// </summary>
        private const string ArgumentsModel = @"
event eB;

fun ForeignWithArgs(m: Worker, n: int);

machine Worker {
  start state Init { ignore eB; }
}

machine Main {
  var w: Worker;
  fun Notify(): int { send w, eB; return 1; }
  start state Init {
    entry {
      w = new Worker();
      ForeignWithArgs(new Worker(), Notify());
    }
  }
}

test tc [main=Main]: { Main, Worker };
";

        private static string generated;
        private static string generatedArguments;

        [OneTimeSetUp]
        public void Compile()
        {
            generated = Generate(Model);
            generatedArguments = Generate(ArgumentsModel);
        }

        private static string Generate(string model)
        {
            var dir = Directory.CreateDirectory(Path.Combine(Path.GetTempPath(), $"ForeignCall_{Guid.NewGuid():N}"));
            try
            {
                var inputFile = Path.Combine(dir.FullName, "model.p");
                File.WriteAllText(inputFile, model);
                var job = new CompilerConfiguration(new DiscardOutput(), dir, new[] { CompilerOutput.PChecker },
                    new[] { inputFile }, "ForeignCall");
                return string.Join("\n", new Compiler().GenerateCodeInMemory(job).Select(f => f.Contents));
            }
            finally
            {
                try { dir.Delete(recursive: true); } catch (IOException) { }
            }
        }

        [Test]
        public void ArgumentsOfAForeignCallAreEvaluatedBeforeItsPrologue()
        {
            // A send or a create in an argument takes its scheduling point as P code. Written after
            // BeginForeignCall, it would be deferred as if foreign code had requested it.
            Assert.That(generatedArguments, Does.Match(
                @"currentMachine\.BeginForeignCall\(\);\s*GlobalFunctions\.ForeignWithArgs\(\s*\w+,\s*\w+,\s*currentMachine\);"));
            Assert.That(generatedArguments, Does.Not.Match(@"BeginForeignCall\(\);[^;]*\bawait\b"));
        }

        [TestCase(@"public\s+async\s+Task\s+CallsForeign\(\)")]
        [TestCase(@"public\s+async\s+Task<PInt>\s+CallsGlobal\(\)")]
        [TestCase(@"public\s+static\s+async\s+Task<PInt>\s+GlobalCallsForeign\(StateMachine currentMachine\)")]
        public void FunctionsThatCallForeignCodeAreAsync(string signature)
        {
            Assert.That(generated, Does.Match(signature));
        }

        [Test]
        public void ForeignCallsTakeTheirSchedulingPointsBeforeUnwinding()
        {
            // Statement call, then a call whose value is assigned.
            Assert.That(generated, Does.Match(
                @"currentMachine\.BeginForeignCall\(\);\s*GlobalFunctions\.Foreign\(currentMachine\);\s*" +
                @"await currentMachine\.EndForeignCallAsync\(\);\s*if \(currentMachine\.HasPendingTransition\)"));
            Assert.That(generated, Does.Match(
                @"currentMachine\.BeginForeignCall\(\);\s*\S+ = \(PInt\)\(GlobalFunctions\.Foreign\(currentMachine\)\);\s*" +
                @"await currentMachine\.EndForeignCallAsync\(\);\s*if \(currentMachine\.HasPendingTransition\)"));
            StringAssert.Contains("await GlobalFunctions.GlobalCallsForeign(currentMachine)", generated);
        }

        [Test]
        public void MonitorCodeCallingForeignCodeIsSynchronous()
        {
            Assert.That(generated, Does.Match(@"public\s+static\s+PInt\s+GlobalCallsForeign\(Monitor currentMachine\)"));

            // The monitor overload and the monitor handler are not bracketed and do not await.
            var monitorOverload = generated.Substring(generated.IndexOf("GlobalCallsForeign(Monitor currentMachine)",
                StringComparison.Ordinal));
            monitorOverload = monitorOverload.Substring(0, monitorOverload.IndexOf("return ", StringComparison.Ordinal));
            StringAssert.DoesNotContain("ForeignCall", monitorOverload);

            var monitor = generated.Substring(generated.IndexOf("class Watch", StringComparison.Ordinal));
            monitor = monitor.Substring(0, monitor.IndexOf("class Main", StringComparison.Ordinal));
            StringAssert.DoesNotContain("ForeignCall", monitor);
            StringAssert.DoesNotContain("await", monitor);
            StringAssert.DoesNotContain("async", monitor);
        }

        private sealed class DiscardOutput : ICompilerOutput
        {
            public void WriteMessage(string msg, SeverityKind severity) { }
            public void WriteFile(CompiledFile file) { }
            public void WriteError(string msg) { }
            public void WriteInfo(string msg) { }
            public void WriteWarning(string msg) { }
        }
    }
}
