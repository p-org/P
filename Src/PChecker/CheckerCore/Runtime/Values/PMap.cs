using System.Collections;
using System.Collections.Generic;
using System.Linq;
using System.Text;
using PChecker.Runtime.Values.Exceptions;

namespace PChecker.Runtime.Values
{
    public sealed class PMap : IPMutableValue, IDictionary<IPValue, IPValue>
    {
        private readonly IDictionary<IPValue, IPValue> map = new Dictionary<IPValue, IPValue>();

        // The hash of a frozen map, computed on first use (see GetHashCode).
        private int? frozenHashCode;
        private bool isFrozen;

        public PMap()
        {
        }

        public PMap(IDictionary<IPValue, IPValue> map)
        {
            this.map = map;
        }

        private void ThrowIfFrozen()
        {
            if (isFrozen)
            {
                throw new PFrozenMutationException();
            }
        }

        public IEnumerator<KeyValuePair<IPValue, IPValue>> GetEnumerator()
        {
            return map.GetEnumerator();
        }

        IEnumerator IEnumerable.GetEnumerator()
        {
            return GetEnumerator();
        }

        public void Add(KeyValuePair<IPValue, IPValue> item)
        {
            ThrowIfFrozen();
            map.Add(MutabilityHelper.FrozenCopy(item.Key), PValues.Clone(item.Value));
        }

        public void Clear()
        {
            ThrowIfFrozen();
            map.Clear();
        }

        public bool Contains(KeyValuePair<IPValue, IPValue> item)
        {
            return map.Contains(item);
        }

        public void CopyTo(KeyValuePair<IPValue, IPValue>[] array, int arrayIndex)
        {
            foreach (var kv in map)
            {
                array[arrayIndex++] = kv;
            }
        }

        public bool Remove(KeyValuePair<IPValue, IPValue> item)
        {
            ThrowIfFrozen();
            return map.Remove(item.Key);
        }

        public int Count => map.Count;
        public bool IsReadOnly => false;

        public void Add(IPValue key, IPValue value)
        {
            ThrowIfFrozen();
            map.Add(MutabilityHelper.FrozenCopy(key), PValues.Clone(value));
        }

        public bool ContainsKey(IPValue key)
        {
            return map.ContainsKey(key);
        }

        public bool Remove(IPValue key)
        {
            ThrowIfFrozen();
            return map.Remove(key);
        }

        public bool TryGetValue(IPValue key, out IPValue value)
        {
            return map.TryGetValue(key, out value);
        }

        public IPValue this[IPValue key]
        {
            get => map[key];
            set
            {
                ThrowIfFrozen();
                if (!map.ContainsKey(key))
                {
                    // A new key is stored: store a frozen copy, as Add does. Tuples are not
                    // IPMutableValue but change in place, so every new key is copied.
                    key = MutabilityHelper.FrozenCopy(key);
                }

                map[key] = value;
            }
        }

        public ICollection<IPValue> Keys => map.Keys;
        public ICollection<IPValue> Values => map.Values;

        public bool Equals(IPValue other)
        {
            return other is PMap otherMap
                   && !map.Keys.Except(otherMap.map.Keys).Any()
                   && !otherMap.map.Keys.Except(map.Keys).Any()
                   && map.All(kv => PValues.SafeEquals(otherMap.map[kv.Key], kv.Value));
        }

        public IPValue Clone()
        {
            return new PMap(map.ToDictionary(
                kv => PValues.Clone(kv.Key),
                kv => PValues.Clone(kv.Value)));
        }

        public void Freeze()
        {
            foreach (var key in map.Keys)
            {
                MutabilityHelper.EnsureFrozen(key);
            }

            isFrozen = true;
        }

        public PSeq CloneKeys()
        {
            return new PSeq(map.Keys.Select(v => PValues.Clone(v)));
        }

        public PSeq CloneValues()
        {
            return new PSeq(map.Values.Select(v => PValues.Clone(v)));
        }

        /// <summary>
        /// The hash covers the keys only. A map that is not frozen can gain and lose keys, so its hash
        /// is computed on every call: a cached hash would go stale, and a set or map would then miss
        /// an element or key equal to it. A frozen map (a set element or map key, or part of one)
        /// cannot change, so it computes its hash once.
        /// </summary>
        public override int GetHashCode()
        {
            if (!isFrozen)
            {
                return ComputeHashCode();
            }

            return frozenHashCode ??= ComputeHashCode();
        }

        private int ComputeHashCode()
        {
            return HashHelper.ComputeHash(map.Keys);
        }

        public override string ToString()
        {
            var sb = new StringBuilder();
            sb.Append("(");
            var sep = "";
            // Iterate keys in a deterministic order (the backing store is unordered):
            // a stable ToString is required for reproducible hashing/logging.
            foreach (var value in map.OrderBy(kv => kv.Key?.ToString() ?? string.Empty, System.StringComparer.Ordinal))
            {
                sb.Append(sep);
                sb.Append("<");
                sb.Append(value.Key);
                sb.Append("->");
                sb.Append(value.Value);
                sb.Append(">");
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
            foreach (var value in map)
            {
                string k = value.Key == null ? "null" : value.Key.ToEscapedString();
                string v = value.Value == null ? "null" : value.Value.ToEscapedString();
                sb.Append(sep);
                sb.Append("<");
                sb.Append(k);
                sb.Append("->");
                sb.Append(v);
                sb.Append(">");
                sep = ", ";
            }

            sb.Append(")");
            return sb.ToString();
        }

        public object ToDict()
        {
            var mapDict = new Dictionary<string, object>();

            foreach (var value in map)
            {
                var mapKey = value.Key.ToEscapedString();
                var mapValue = value.Value.ToDict();

                mapDict.Add(mapKey, mapValue);
            }

            return mapDict;
        }
    }
}