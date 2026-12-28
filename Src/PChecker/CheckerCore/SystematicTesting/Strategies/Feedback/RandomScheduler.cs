using System.Collections.Generic;
using System.Linq;
using PChecker.Generator.Object;
using PChecker.Random;
using PChecker.SystematicTesting.Operations;
using PChecker.SystematicTesting.Strategies;

namespace PChecker.SystematicTesting.Strategies.Probabilistic;

internal class RandomScheduler : IScheduler
{
    private protected readonly List<AsyncOperation> EnabledBuffer = new List<AsyncOperation>();

    private readonly IRandomValueGenerator _randomValueGenerator;
    public RandomScheduler(IRandomValueGenerator randomValueGenerator)
    {
        _randomValueGenerator = randomValueGenerator;
    }

    public bool GetNextOperation(AsyncOperation current, IEnumerable<AsyncOperation> ops, out AsyncOperation next)
    {
        var enabledOperations = EnabledOperations.Collect(ops, EnabledBuffer);
        next = null;
        if (enabledOperations.Count == 0)
        {
            return false;
        }

        next = enabledOperations.Count == 1
            ? enabledOperations[0]
            : enabledOperations[_randomValueGenerator.Next(enabledOperations.Count)];
        enabledOperations.Clear();
        return true;
    }

    public void Reset()
    {
    }

    public bool PrepareForNextIteration()
    {
        return true;
    }

    IScheduler IScheduler.Mutate()
    {
        return new RandomScheduler(((ControlledRandom)_randomValueGenerator).Mutate());
    }

    IScheduler IScheduler.New()
    {
        return new RandomScheduler(((ControlledRandom)_randomValueGenerator).New());
    }
}