using System;
using System.Collections.Generic;
using PChecker.Runtime.StateMachines;

/// <summary>
/// Vector clock of a state machine.
/// </summary>
/// <remarks>
/// The clock is sparse: it has an entry for its own machine and for each machine it has heard
/// from, directly or through others, as two arrays sorted by <see cref="StateMachineId.Value"/>.
/// Missing entries mean 0. A clock as long as the highest machine id would make the clocks of a
/// schedule take memory quadratic in the number of machines, also when they never communicate.
/// A send copies the sender's clock: the copy shares the array of ids, which no clock changes in
/// place (<see cref="Merge"/> replaces it when it adds ids), and copies the array of times.
/// </remarks>
public class VectorTime
{
    // Ids of the machines that have an entry, in ascending order. Never changed in place, so
    // copies share it.
    private int[] ids;

    // times[i] is the entry of the machine ids[i].
    private int[] times;

    // Id of the owning state machine, and the index of its entry, which every clock has.
    private readonly int ownId;
    private int ownIndex;

    public VectorTime(StateMachineId stateMachineId)
        : this(checked((int)stateMachineId.Value))
    {
    }

    internal VectorTime(int ownId)
    {
        this.ownId = ownId;
        ids = new[] { ownId };
        times = new int[1];
        ownIndex = 0;
    }

    // Clone constructor (creates a snapshot of the vector clock)
    public VectorTime(VectorTime other)
    {
        ownId = other.ownId;
        ownIndex = other.ownIndex;
        ids = other.ids;
        times = (int[])other.times.Clone();
    }

    /// <summary>
    /// The number of entries the clock stores.
    /// </summary>
    internal int EntryCount => ids.Length;

    // Increment the logical clock for this state machine
    public void Increment()
    {
        times[ownIndex]++;
    }

    // Merge another vector clock into this one, taking the maximum timestamp per state machine.
    public void Merge(VectorTime otherTime)
    {
        var otherIds = otherTime.ids;
        var otherTimes = otherTime.times;
        if (ReferenceEquals(otherIds, ids))
        {
            for (var i = 0; i < times.Length; i++)
            {
                times[i] = Math.Max(times[i], otherTimes[i]);
            }

            return;
        }

        // Count the ids of the other clock that this one lacks.
        var added = 0;
        for (int i = 0, j = 0; j < otherIds.Length;)
        {
            if (i < ids.Length && ids[i] < otherIds[j])
            {
                i++;
            }
            else
            {
                if (i == ids.Length || ids[i] != otherIds[j])
                {
                    added++;
                }
                else
                {
                    i++;
                }

                j++;
            }
        }

        if (added == 0)
        {
            // Every id of the other clock is in this one: update the times in place.
            for (int i = 0, j = 0; j < otherIds.Length; j++)
            {
                while (ids[i] < otherIds[j])
                {
                    i++;
                }

                times[i] = Math.Max(times[i], otherTimes[j]);
            }

            return;
        }

        var mergedIds = new int[ids.Length + added];
        var mergedTimes = new int[mergedIds.Length];
        for (int i = 0, j = 0, k = 0; k < mergedIds.Length; k++)
        {
            if (j == otherIds.Length || (i < ids.Length && ids[i] < otherIds[j]))
            {
                mergedIds[k] = ids[i];
                mergedTimes[k] = times[i++];
            }
            else if (i == ids.Length || otherIds[j] < ids[i])
            {
                mergedIds[k] = otherIds[j];
                mergedTimes[k] = otherTimes[j++];
            }
            else
            {
                mergedIds[k] = ids[i];
                mergedTimes[k] = Math.Max(times[i++], otherTimes[j++]);
            }
        }

        ids = mergedIds;
        times = mergedTimes;
        ownIndex = Array.BinarySearch(ids, ownId);
    }

    // Compare this vector clock to another (partial order over vector clocks).
    // Follows the IComparable convention: negative => this happens-BEFORE other;
    // positive => this happens-AFTER other; 0 => clocks are equal or concurrent.
    // Missing entries are treated as 0.
    public int CompareTo(VectorTime other)
    {
        bool atLeastOneLess = false;
        bool atLeastOneGreater = false;

        for (int i = 0, j = 0; i < ids.Length || j < other.ids.Length;)
        {
            NextPair(other, ref i, ref j, out var thisTime, out var otherTime);
            if (thisTime < otherTime)
            {
                atLeastOneLess = true;
            }
            else if (thisTime > otherTime)
            {
                atLeastOneGreater = true;
            }
            if (atLeastOneLess && atLeastOneGreater)
            {
                return 0;
            }
        }
        if (atLeastOneLess && !atLeastOneGreater)
        {
            return -1;
        }
        if (atLeastOneGreater && !atLeastOneLess)
        {
            return 1;
        }
        return 0;
    }

    /// <summary>
    /// Walks the ids of this clock and another in ascending order: returns the entries of both
    /// clocks for the next id that either has, and advances past it.
    /// </summary>
    private void NextPair(VectorTime other, ref int i, ref int j, out int thisTime, out int otherTime)
    {
        if (j == other.ids.Length || (i < ids.Length && ids[i] < other.ids[j]))
        {
            thisTime = times[i++];
            otherTime = 0;
        }
        else if (i == ids.Length || other.ids[j] < ids[i])
        {
            thisTime = 0;
            otherTime = other.times[j++];
        }
        else
        {
            thisTime = times[i++];
            otherTime = other.times[j++];
        }
    }

    public override string ToString()
    {
        var elements = new List<string>();
        for (var i = 0; i < ids.Length; i++)
        {
            if (times[i] != 0)
            {
                elements.Add($"StateMachine {ids[i]}: {times[i]}");
            }
        }
        return $"[{string.Join(", ", elements)}]";
    }

    public override bool Equals(object obj) => obj is VectorTime other && IsEqualTo(other);

    private bool IsEqualTo(VectorTime other)
    {
        for (int i = 0, j = 0; i < ids.Length || j < other.ids.Length;)
        {
            NextPair(other, ref i, ref j, out var thisTime, out var otherTime);
            if (thisTime != otherTime)
            {
                return false;
            }
        }
        return true;
    }

    public override int GetHashCode()
    {
        int hash = 17;
        for (var i = 0; i < ids.Length; i++)
        {
            if (times[i] != 0)
            {
                hash = hash * 31 + ids[i];
                hash = hash * 31 + times[i];
            }
        }
        return hash;
    }
}
