using System.Collections;
using System.Collections.Generic;
using System.Linq;
using System.Text;
using PChecker.Runtime.Values.Exceptions;

namespace PChecker.Runtime.Values
{
    public sealed class PSeq : IPMutableValue, IReadOnlyList<IPValue>
    {
        private readonly List<IPValue> values = new List<IPValue>();

        // The hash of a frozen sequence, computed on first use (see GetHashCode).
        private int? frozenHashCode;
        private bool isFrozen;

        public PSeq()
        {
        }

        public PSeq(IEnumerable<IPValue> values)
        {
            this.values = values.ToList();
        }

        private void ThrowIfFrozen()
        {
            if (isFrozen)
            {
                throw new PFrozenMutationException();
            }
        }

        public void Freeze()
        {
            foreach (var value in values)
            {
                MutabilityHelper.EnsureFrozen(value);
            }

            isFrozen = true;
        }

        public IPValue Clone()
        {
            return new PSeq(values.Select(item => PValues.Clone(item)));
        }

        public bool Equals(IPValue other)
        {
            return other is PSeq otherValue && Equals(otherValue);
        }

        public IEnumerator<IPValue> GetEnumerator()
        {
            return values.GetEnumerator();
        }

        IEnumerator IEnumerable.GetEnumerator()
        {
            return GetEnumerator();
        }

        public int Count => values.Count;

        public IPValue this[int index]
        {
            get => values[index];
            set
            {
                ThrowIfFrozen();
                values[index] = value;
            }
        }

        private int ComputeHashCode()
        {
            return HashHelper.ComputeHash(values);
        }

        public void Add(IPValue item)
        {
            ThrowIfFrozen();
            values.Add(PValues.Clone(item));
        }

        public void Insert(int index, IPValue item)
        {
            ThrowIfFrozen();
            values.Insert(index, PValues.Clone(item));
        }

        public void RemoveAt(int index)
        {
            ThrowIfFrozen();
            values.RemoveAt(index);
        }

        public bool Contains(IPValue item)
        {
            return values.Contains(item);
        }

        private bool Equals(PSeq other)
        {
            return other != null && values.SequenceEqual(other.values);
        }

        /// <summary>
        /// A sequence that is not frozen can change in place, through its indexer or through one of
        /// its elements (a tuple field, an inner sequence), so its hash is computed on every call: a
        /// cached hash would go stale, and a set or map would then miss an element or key equal to
        /// it. A frozen sequence (a set element or map key, or part of one) cannot change, so it
        /// computes its hash once.
        /// </summary>
        public override int GetHashCode()
        {
            if (!isFrozen)
            {
                return ComputeHashCode();
            }

            return frozenHashCode ??= ComputeHashCode();
        }

        public override string ToString()
        {
            var sb = new StringBuilder();
            sb.Append("(");
            var sep = "";
            foreach (var value in values)
            {
                sb.Append(sep);
                sb.Append(value);
                sep = ", ";
            }

            sb.Append(")");
            return sb.ToString();
        }

        public string ToEscapedString()
        {
            var sb = new StringBuilder();
            sb.Append("(");
            var sep = "";
            foreach (var value in values)
            {
                var v = value == null ? "null" : value.ToEscapedString();
                sb.Append(sep);
                sb.Append(v);
                sep = ", ";
            }

            sb.Append(")");
            return sb.ToString();
        }

        public object ToDict()
        {
            return values.Select(value => value == null ? null : value.ToDict()).ToList();
        }
    }
}